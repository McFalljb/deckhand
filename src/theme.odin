package main

// Design tokens: every size, colour and timing the chrome uses lives here.
// ui.odin reads only these (no raw numbers or colours there). Sizes are
// logical px on a 4/8 grid; ui.odin multiplies by app.dpi.
//
// A look (Theme_Id) is a preset of the colour tokens; the terminal's
// default colours for each look are in term_palette.odin (the core answers
// programs' colour queries from them), matched so pi's TUI blends with the
// chrome. It is switched live
// with the set_theme command and stored in State.settings.theme. Each look
// has a dark (THEMES) and a light (THEMES_LIGHT) variant; set_appearance
// picks one (system, light, dark), State.settings.appearance.

import "core:time"
import "core"

// ---- spacing (4/8 grid) ----
SP_1 :: 4
SP_2 :: 8
SP_3 :: 12
SP_4 :: 16
SP_6 :: 24

// Spacing roles: which step of the grid each kind of gap uses, so the same
// relation reads the same everywhere (rows, bars, menus).
GAP_INLINE :: SP_2 // between a row's parts: icon, text, time, buttons
GAP_BUTTONS :: SP_1 // between adjacent buttons of one group
GAP_GROUP :: SP_3 // between button groups (a separator sits in it)
GAP_SECTION :: SP_3 // between the left column's sections
PAD_ROW :: SP_2 // a row's inner left and right padding
PAD_OVERLAY :: SP_1 // inside menus, the settings popover and the sheet
SEPARATOR_H :: 16 // a vertical separator between button groups

// Smallest to largest, as the gear shows them.
TEXT_SIZE_ORDER :: [4]core.Text_Size{.Small, .Medium, .Default, .Large}
// UI body and secondary (small) text per size, logical px.
TYPE_UI_PX := [core.Text_Size][2]f32 {
	.Small   = {12, 11},
	.Medium  = {13, 11},
	.Default = {14, 12},
	.Large   = {15, 13},
}
// Weights: OR'ed into Clay's fontId (font kind | FONT_BOLD), real bold faces.
WEIGHT_REGULAR :: 0
WEIGHT_BOLD :: FONT_BOLD
WEIGHT_HEADER :: FONT_SEMIBOLD // section headers (sidebar sections, panels, Settings groups, the bell's days)

// ---- shape ----
RADIUS_SM :: 4
RADIUS_MD :: 6
FOCUS_RING_W :: 1 // text field outline in the accent colour
CARET_W :: 1.5

// ---- sizes ----
ROW_H :: 30 // project and session rows (28–32)
HEADER_H :: 28 // section headers
TAB_STRIP_H :: 40
TAB_H :: 28
TAB_MIN_W :: 72 // a tab's width without its close button's room
TAB_MAX_W :: 200 // longer titles are cut with an ellipsis
BAR_H :: 44 // confirmation bar (its smallest height: a long summary wraps)
CONFIRM_LINES :: 4 // the most lines a confirmation's summary takes; the last is cut with an ellipsis
BUTTON_H :: 28
DOT :: 6 // a dot (unread, a machine's link, a job's run)
MARK :: 12 // a status mark (icons.odin draw_mark): every state in one box, so nothing moves when it changes
PANEL_ROW_H :: 24 // panel rows in the right column (denser than session rows)
// Icons (icons.odin): vector shapes on a 16-unit grid, one stroke width.
ICON_SIZE :: 16
ICON_SIZE_SM :: 14 // on rows and tabs
ICON_STROKE :: 1.25 // logical px (rounded to whole device px)
// Top bar toolbar (ui_toolbar.odin): icon buttons and the search pill.
TOOL_BUTTON :: TAB_H // square icon buttons
SEARCH_W :: 280 // the "Search or run a command" pill, when the bar has room
SEARCH_MIN_ROOM :: 160 // the bar's free width (beyond the pill) it keeps before the pill becomes an icon
NEW_MENU_W :: 24 // the chevron beside the tab strip's "+" (≥ 24pt hit target)
// Settings popover (the stopgap until the Settings tab) and the shortcuts sheet.
POPOVER_W :: 300
POPOVER_ROW_H :: 30
SEGMENT_H :: 24 // appearance segmented control
SEGMENT_PAD :: SP_1 + 2 // a segment's left and right padding where four share a row (text size)
SWATCH :: 20 // look swatches
SWITCH_W :: 28 // on/off switches
SWITCH_H :: 16
CHIP_SMALL_H :: 22 // the gear's "Notify me about" toggles
BELL_POP_W :: 380 // the bell's popover (ui_bell.odin)
BELL_ROW_H :: 44 // an entry: what happened, then where
BELL_GROUP_H :: 24 // "Today", "Earlier"
TOP_BAR_COMPACT_W :: 640 // a narrower top bar shows the agent's initial without its name
SHEET_W :: 520
SHEET_TOP :: 72
SHEET_ROW_H :: 26
KEYCAP_PAD :: 6 // shortcut keycaps
DISABLED_ALPHA :: 0.45 // a button whose action does not apply now
// The prompt rail (prompt_rail.odin): RAIL_DOT dots RAIL_GAP apart (closer when many), centred on
// a line in the middle of the pad right of the terminal's cell grid, kept RAIL_MARGIN from its top
// and bottom. The pointer takes RAIL_HIT across the line (inside the pad); a move within RAIL_NEAR
// of the edge (or a scroll) wakes it
// from RAIL_REST_ALPHA to full and goes back RAIL_AWAKE_FOR after. The current prompt's dot is
// RAIL_DOT_CURRENT in the accent; a hovered one RAIL_DOT_HOVER, its card at most RAIL_CARD_W. A
// jump washes its line in the accent at RAIL_FLASH_ALPHA, easing out over DUR_FLASH.
RAIL_DOT :: 5
RAIL_DOT_CURRENT :: 6
RAIL_DOT_HOVER :: 8
RAIL_GAP :: 10
RAIL_MARGIN :: SP_6
RAIL_HIT :: 12
RAIL_NEAR :: 56
RAIL_CARD_W :: 360
RAIL_AWAKE_FOR :: 1500 * time.Millisecond
RAIL_REST_ALPHA :: 0.6 // plainly there at rest, on dark looks too; still quieter than the text
RAIL_CURRENT_ALPHA :: 0.9
RAIL_FLASH_ALPHA :: 0.16
// Tooltips: after the pointer rests on a control; label and shortcut.
TIP_DELAY :: 500 * time.Millisecond
TIP_H :: 24
TIP_OFFSET :: 18 // below the pointer
// Left column (ui_sidebar.odin): the Open, Projects (a tree: a project's
// sessions under it) and Chats sections in one scrolling list.
PINNED_GAP :: SP_3 // between a list's pinned rows and the rest (a thin line in it)
CHIP_H :: 24 // quick filter chips
CHIP_PAD :: SP_3 // a chip's left and right padding
TREE_CHEVRON :: SP_3 // the fold chevron's box on a project row
TREE_INDENT :: TREE_CHEVRON + GAP_INLINE // a project's sessions line up with its icon
TREE_SHOW :: 8 // sessions shown under a project before "Show more"
KIND_ICON :: ICON_SIZE_SM // folder (project) or bubble (chat) on rows and tabs
HARNESS_ICON_SIZE :: ICON_SIZE_SM // pi or Claude on session rows and agent tabs (sidebar.odin: Harness)
MENU_LOGO_SIZE :: ICON_SIZE // a harness's logo in a menu (the New session picker)
FIELD_H :: 28 // the filter field
ROW_BUTTON :: ROW_H - SP_3 // pin, new chat and close buttons on a hovered row
// The left column's tabs (Sessions | Files) and the Files tab (ui_files.odin).
LEFT_TABS_H :: SEGMENT_H + 4 // the segmented switch under the title bar
FILES_ROW_H :: 24 // tree rows (denser than session rows)
FILES_INDENT :: 12 // per folder level
FILES_TOOL :: ROW_BUTTON // header icon buttons
FILES_DRAG_START :: 4 // px the pointer moves before a press on a row becomes a drag
FILES_SCROLL_THUMB :: 3 // the list's scroll indicator
// Context and sort menus.
MENU_W :: 220
MENU_W_MAX :: 360 // a menu grows to its longest row up to this; longer labels are cut
SHADOW_Y :: 2 // a floating box's shadow: offset down
SHADOW_SPREAD :: 3 // and how far it reaches past each edge (two layers: this and twice this)
MENU_ROW_H :: 26
MENU_SEP_H :: SP_2
// Column dividers (drag to resize; double-click resets).
DIVIDER_HIT :: 6 // grab width across the 1 px line
CENTRE_MIN :: 360 // the terminal never gets narrower; small windows shrink the columns first
WINDOW_MIN_W :: core.LEFT_MIN + CENTRE_MIN + core.RIGHT_MIN // the window's smallest size (its layout is audited down to it)
WINDOW_MIN_H :: 480
RESIZE_THROTTLE :: 120 * time.Millisecond // terminal grid (and PTY) resizes while a divider is dragged
TERM_PAD :: SP_3 // between the terminal pane edge and its cell grid
// Title bar (macOS): the top bar (tab strip and the sidebar's top) is the
// title bar; the traffic lights sit centred in it, over the left column.
LIGHTS_X :: SP_4 + SP_1 // first traffic light's left edge
LIGHTS_W :: 3 * SP_6 // the three lights and their gaps (drawn by the OS; keep clear)
// Command palette (⌘K): a floating box near the top of the window.
PALETTE_W :: 600
PALETTE_TOP :: 72 // from the window top
PALETTE_ROWS :: 9 // visible result rows; the list scrolls past them
PALETTE_RESULTS_MAX :: 300 // only PALETTE_ROWS are drawn; the cap keeps sorting cheap
PALETTE_RECENT_MAX :: 8
PALETTE_KIND_W :: 64 // right-hand column: kind or shortcut
// The agent's chat drawer (⌘J): slides over the right side of the body,
// under the top bar and the confirmation bar; pinned, it is a column.
// Width in State.layout.drawer_width (DRAWER_WIDTH_* in state.odin).
DRAWER_MAX_FRACTION :: 0.7 // of the space right of the left column
DRAWER_PAD :: SP_4 // around the chat column
AVATAR :: 22 // the agent's initial in a circle
BUBBLE_MAX_FRACTION :: 0.85 // user messages: of the chat column
CHAT_GAP :: SP_3 // between chat items
CHAT_FIELD_LINES :: 8 // message field lines shown before it scrolls with the caret
CODE_PAD :: SP_2 // inside code blocks
BADGE_H :: 16 // unread count on the top bar button
// The Deck view (ui_deck.odin): the centre as a grid of session cards.
DECK_PAD :: SP_4 // around the grid
DECK_CARD_W :: 288 // every card's width: as many columns as fit, never stretched
DECK_CARD_W_ONE :: 360 // one column only: up to this wide (the centre's width, less its padding)
DECK_GAP :: SP_3 // between cards, across and down
DECK_CARD_PAD :: SP_3 // inside a card, left and right
DECK_CARD_PAD_Y :: 10 // and above and below
DECK_BODY_LINES :: 2 // the agent's message on a card that needs you (working and finished: one; idle: none)
DECK_RING :: 2 // the keyboard's card: an accent ring this wide,
DECK_RING_GAP :: 2 // this far outside the card (inside the grid's top padding: SP_1)
// Needs you (and errors): the card's fill tinted with its status colour, with a hairline of it
DECK_TINT_DARK :: 0.09
DECK_TINT_LIGHT :: 0.07
DECK_EDGE_ALPHA :: 0.30
DECK_IDLE_FILL :: 0.55 // an idle card's fill: bg_elevated this far towards bg_app (quieter)

// ---- motion ----
DUR_HOVER :: 120 * time.Millisecond // hover fades, ease-out
DUR_SWITCH :: 160 * time.Millisecond // selection/tab switch, ease-out
DUR_SLIDE :: 180 * time.Millisecond // the agent's drawer in and out, ease-out
// A status that turns waiting, finished or error (ui.odin flash, status_flash): its row and tab
// wash in its colour, peaking at FLASH_ALPHA over the background and easing out (quadratic) over
// DUR_FLASH; its mark pops to 1 + FLASH_POP and settles over the first FLASH_POP_PART of it.
DUR_FLASH :: 600 * time.Millisecond
FLASH_ALPHA :: 0.12 // body and secondary text stay 4.5:1 over its peak in every look; muted words keep 3/4 of their contrast (flash_test)
FLASH_POP :: 0.25
FLASH_POP_PART :: 0.5
// Only a status that began at most FLASH_FRESH ago flashes, and none that began before the window
// (or another machine's link) was up FLASH_SETTLE: a connect's many rows stay still.
FLASH_FRESH :: 2 * time.Second
FLASH_SETTLE :: 1 * time.Second
// A copied terminal selection (term_view.odin): a soft band of the text colour sweeps across it
// once, SHINE_W of its width wide, at most SHINE_ALPHA.
DUR_SHINE :: 250 * time.Millisecond
SHINE_W :: 0.3
SHINE_ALPHA :: 0.22
// Split panes (ui_pane_motion.odin). A pane without the keyboard is dimmed: the background's
// colour over its content at PANE_DIM (per look, dark and light; body text keeps 7:1 and
// secondary text 4.5:1 under it: pane_motion_test), fading over DUR_DIM when the focus moves. The
// focus line glides from the strip it was under to the new one over DUR_GLIDE. A zoom or restore
// (⇧⌘↩) switches the layout at once; an outline of the pane (ZOOM_GHOST_ALPHA of the accent at the
// start, fading out) eases from its old rect to its new one over DUR_ZOOM. All ease-out cubic.
DUR_DIM :: 120 * time.Millisecond
DUR_GLIDE :: 140 * time.Millisecond
DUR_ZOOM :: 160 * time.Millisecond
PANE_DIM := [core.Theme_Id]f32{.Graphite = 0.10, .Warm = 0.10, .Ghostty = 0.12, .Study06 = 0.10}
PANE_DIM_LIGHT := [core.Theme_Id]f32{.Graphite = 0.06, .Warm = 0.06, .Ghostty = 0.06, .Study06 = 0.06}
ZOOM_GHOST_ALPHA :: 0.55
ZOOM_GHOST_W :: 2 // its line, logical px
// Peek (ui_peek.odin): its panel and scrim fade in over DUR_PEEK (ease-out cubic) while the panel
// rises PEEK_RISE into place; under Reduce motion it is just there.
DUR_PEEK :: 120 * time.Millisecond
PEEK_RISE :: SP_2
// Its panel: PEEK_FRAC of the centre each way, grown to show a terminal's grid whole when it can,
// at least PEEK_MIN_W x PEEK_MIN_H, at most the centre less PEEK_MARGIN each side (the window's,
// when the centre is narrower than that); PEEK_PAD inside it; a header PEEK_HEAD_H tall.
PEEK_FRAC :: 0.7
PEEK_MIN_W :: 360
PEEK_MIN_H :: 220
PEEK_MARGIN :: SP_4
PEEK_PAD :: SP_1
PEEK_HEAD_H :: BUTTON_H + SP_2
PEEK_NOTE_H :: SP_6 // "Looking only · ⌘↩ to open" ("Open to answer" while its tab waits) under the header
PULSE_FPS :: 10 // "running" dot redraw rate; no redraws without a running dot
PULSE_PERIOD :: 1600 * time.Millisecond
PULSE_MIN :: 0.4 // dimmest point of the running dot (alpha)
SPIN_STEPS :: 12 // a working mark's turn, in PULSE_FPS steps (1.2 s)
IDLE_ALPHA :: 0.45 // an idle mark's quiet dot
// Tints towards the text colour (0..1): secondary button at rest and on
// hover, primary button on hover; an exited session's dot alpha.
TINT_BUTTON :: 0.06
TINT_BUTTON_HOVER :: 0.12
TINT_PRIMARY_HOVER :: 0.15
TINT_SEGMENT :: 0.16 // the chosen segment of a segmented control
EXITED_ALPHA :: 0.5
QUESTION_ALPHA :: 0.55 // pi asked something (softer than "waiting for you")
SCROLL_STEP :: 10 // px per wheel unit in the chrome's lists

// ---- colours ----

Theme :: struct {
	font_family:    string, // terminal/code only; UI chrome uses DEFAULT_UI_FAMILY
	// surfaces
	bg_app:         core.Rgba, // centre column; equals the terminal background
	bg_sidebar:     core.Rgba,
	bg_panel:       core.Rgba, // right column
	bg_elevated:    core.Rgba, // bars, buttons
	bg_field:       core.Rgba, // text fields
	hover:          core.Rgba, // overlay on any surface (alpha)
	selected:       core.Rgba, // overlay on any surface (alpha)
	// text
	text:           core.Rgba,
	text_secondary: core.Rgba,
	text_muted:     core.Rgba,
	text_on_accent: core.Rgba,
	border:         core.Rgba,
	// one accent: focus and the primary action
	accent:         core.Rgba,
	dock_accent:    core.Rgba,
	dock_bg:        core.Rgba,
	dock_sel:       core.Rgba,
	dock_line:      core.Rgba,
	atlas_accent:   core.Rgba,
	atlas_bg:       core.Rgba,
	atlas_sel:      core.Rgba,
	atlas_line:     core.Rgba,
	selection:      core.Rgba, // text selection in fields (alpha)
	scrim:          core.Rgba, // behind the command palette (alpha)
	shadow:         core.Rgba, // under menus and popovers (alpha; overlay_shadow)
	// status
	running:        core.Rgba,
	waiting:        core.Rgba, // waiting for you
	done:           core.Rgba,
	error:          core.Rgba,
	// the terminal's selected cells' background (text keeps its colour); the terminal's default
	// colours are its own (term_palette.odin)
	term_selection: core.Rgba,
}

// Keep both tables in sync with ui/deckhand/themes/*.lua; web/tools/theme.mjs reads them.
THEMES := [core.Theme_Id]Theme {
	// Neutral dark: zinc greys, a calm blue accent.
	.Graphite = {
		font_family    = "Menlo",
		bg_app         = {0x14, 0x14, 0x15, 255},
		bg_sidebar     = {0x18, 0x18, 0x1a, 255},
		bg_panel       = {0x1c, 0x1c, 0x1f, 255},
		bg_elevated    = {0x21, 0x21, 0x24, 255},
		bg_field       = {0x0f, 0x0f, 0x11, 255},
		hover          = {0xff, 0xff, 0xff, 10},
		selected       = {0xff, 0xff, 0xff, 18},
		text           = {0xec, 0xec, 0xee, 255},
		text_secondary = {0xb4, 0xb4, 0xbc, 255},
		text_muted     = {0xb4, 0xb4, 0xbc, 255},
		text_on_accent = {0x0b, 0x10, 0x20, 255},
		border         = {0xff, 0xff, 0xff, 20},
		accent         = {0xa5, 0xc3, 0xff, 255},
		dock_accent    = {0x9e, 0xe5, 0xdb, 255},
		dock_bg        = {0x15, 0x26, 0x27, 255},
		dock_sel       = {0x20, 0x39, 0x39, 255},
		dock_line      = {0x31, 0x54, 0x52, 255},
		atlas_accent   = {0xd2, 0xbe, 0xff, 255},
		atlas_bg       = {0x24, 0x22, 0x32, 255},
		atlas_sel      = {0x34, 0x30, 0x4a, 255},
		atlas_line     = {0x51, 0x47, 0x6d, 255},
		selection      = {0x7a, 0xa2, 0xf7, 35},
		scrim          = {0x00, 0x00, 0x00, 179},
		shadow         = {0x00, 0x00, 0x00, 128},
		running        = {0x81, 0xd8, 0xe3, 255},
		waiting        = {0xff, 0xd3, 0x7d, 255},
		done           = {0x9b, 0xd9, 0xa6, 255},
		error          = {0xff, 0xb4, 0xb1, 255},
		term_selection = {0x2d, 0x3e, 0x5b, 255},
	},
	// Warm dark: brown-greys, a terracotta accent.
	.Warm = {
		font_family    = "Menlo",
		bg_app         = {0x1b, 0x18, 0x15, 255},
		bg_sidebar     = {0x24, 0x1f, 0x1b, 255},
		bg_panel       = {0x29, 0x23, 0x1f, 255},
		bg_elevated    = {0x2e, 0x28, 0x23, 255},
		bg_field       = {0x15, 0x11, 0x0f, 255},
		hover          = {0xff, 0xf0, 0xdc, 12},
		selected       = {0x40, 0x2e, 0x25, 255},
		text           = {0xed, 0xe4, 0xd8, 255},
		text_secondary = {0xd5, 0xc6, 0xb5, 255},
		text_muted     = {0xd0, 0xc3, 0xb2, 255},
		text_on_accent = {0x1b, 0x12, 0x06, 255},
		border         = {0x3a, 0x32, 0x2b, 255},
		accent         = {0xff, 0xb8, 0x8b, 255},
		dock_accent    = {0xa0, 0xe7, 0xc8, 255},
		dock_bg        = {0x1d, 0x29, 0x25, 255},
		dock_sel       = {0x29, 0x3d, 0x34, 255},
		dock_line      = {0x40, 0x59, 0x4d, 255},
		atlas_accent   = {0xe1, 0xc0, 0xff, 255},
		atlas_bg       = {0x2b, 0x23, 0x31, 255},
		atlas_sel      = {0x3d, 0x30, 0x47, 255},
		atlas_line     = {0x5c, 0x48, 0x6a, 255},
		selection      = {0xe0, 0x89, 0x5f, 37},
		scrim          = {0x0c, 0x08, 0x05, 179},
		shadow         = {0x0f, 0x08, 0x04, 79},
		running        = {0x9e, 0xd8, 0xef, 255},
		waiting        = {0xff, 0xd1, 0x7e, 255},
		done           = {0xc0, 0xdb, 0x8a, 255},
		error          = {0xff, 0xb3, 0xae, 255},
		term_selection = {0x50, 0x34, 0x28, 255},
	},
	// Ghostty's defaults with no user config (Ghostty v1.4.0, vendor/ghostty):
	// background #282C34 and foreground #FFFFFF (src/config/Config.zig,
	// `background`/`foreground`), cursor = foreground (`cursor-color` null),
	// palette 0–15 from src/terminal/color.zig `Name.default`, font
	// JetBrains Mono (src/font/embedded.zig), 13 pt on macOS (`font-size`).
	// Chrome and status colours are derived from those for contrast.
	.Ghostty = {
		font_family    = "JetBrains Mono",
		bg_app         = {0x28, 0x2c, 0x34, 255},
		bg_sidebar     = {0x1c, 0x20, 0x27, 255},
		bg_panel       = {0x22, 0x27, 0x30, 255},
		bg_elevated    = {0x2d, 0x33, 0x3d, 255},
		bg_field       = {0x15, 0x19, 0x1f, 255},
		hover          = {0xe0, 0xeb, 0xff, 11},
		selected       = {0x2c, 0x38, 0x4a, 255},
		text           = {0xe6, 0xe6, 0xe6, 255},
		text_secondary = {0xc7, 0xce, 0xda, 255},
		text_muted     = {0xc0, 0xcb, 0xda, 255},
		text_on_accent = {0x1d, 0x1f, 0x21, 255},
		border         = {0x37, 0x3e, 0x49, 255},
		accent         = {0xa9, 0xd2, 0xff, 255}, // bright blue
		dock_accent    = {0xa5, 0xec, 0xd9, 255},
		dock_bg        = {0x17, 0x27, 0x28, 255},
		dock_sel       = {0x20, 0x3b, 0x39, 255},
		dock_line      = {0x33, 0x56, 0x52, 255},
		atlas_accent   = {0xdc, 0xc1, 0xff, 255},
		atlas_bg       = {0x26, 0x22, 0x33, 255},
		atlas_sel      = {0x37, 0x2f, 0x49, 255},
		atlas_line     = {0x52, 0x46, 0x6e, 255},
		selection      = {0x7a, 0xa6, 0xda, 31},
		scrim          = {0x07, 0x0a, 0x11, 179},
		shadow         = {0x09, 0x0b, 0x11, 89},
		running        = {0xa1, 0xdf, 0xdb, 255}, // cyan
		waiting        = {0xfb, 0xd4, 0x8a, 255}, // yellow
		done           = {0xcd, 0xdd, 0x80, 255}, // green
		error          = {0xff, 0xb6, 0xb6, 255},
		term_selection = {0x34, 0x45, 0x61, 255},
	},
	// Study 06 (the Lua window's default look, ui/deckhand/themes/study06.lua): the same values.
	.Study06 = {
		font_family    = "JetBrains Mono",
		bg_app         = {0x11, 0x14, 0x19, 255},
		bg_sidebar     = {0x18, 0x1c, 0x22, 255},
		bg_panel       = {0x19, 0x1f, 0x28, 255},
		bg_elevated    = {0x1e, 0x25, 0x30, 255},
		bg_field       = {0x0e, 0x12, 0x18, 255},
		hover          = {255, 255, 255, 12},
		selected       = {0x20, 0x2f, 0x46, 255},
		text           = {0xe6, 0xeb, 0xf3, 255},
		text_secondary = {0xb7, 0xc4, 0xd6, 255},
		text_muted     = {0xb4, 0xc0, 0xd2, 255},
		text_on_accent = {0x0b, 0x10, 0x20, 255},
		border         = {0x2b, 0x30, 0x3a, 255},
		accent         = {0x9d, 0xca, 0xff, 255},
		dock_accent    = {0x93, 0xe9, 0xcf, 255},
		dock_bg        = {0x13, 0x26, 0x29, 255},
		dock_sel       = {0x1f, 0x3b, 0x3a, 255},
		dock_line      = {0x2b, 0x54, 0x50, 255},
		atlas_accent   = {0xcd, 0xbb, 0xff, 255},
		atlas_bg       = {0x23, 0x1f, 0x35, 255},
		atlas_sel      = {0x31, 0x2b, 0x49, 255},
		atlas_line     = {0x49, 0x3e, 0x70, 255},
		selection      = {0x98, 0xc3, 0xff, 39},
		scrim          = {0x02, 0x04, 0x0a, 184},
		shadow         = {0x03, 0x06, 0x0c, 89},
		running        = {0x87, 0xd8, 0xea, 255},
		waiting        = {0xff, 0xcf, 0x89, 255},
		done           = {0x8b, 0xe6, 0xc9, 255},
		error          = {0xff, 0xac, 0xa5, 255},
		term_selection = {0x1f, 0x2b, 0x3d, 255},
	},
}

// The light variant of each look (same font). Body text keeps at least
// 4.5:1 on every surface, muted text and the accent at least 3:1, status
// colours (also used as text) 4.5:1; theme_test.odin checks every look in
// both appearances. Terminal colours 1-6 reach 4.5:1 on the background,
// their bright variants 3:1; 7 and 15 are light greys (backgrounds).
THEMES_LIGHT := [core.Theme_Id]Theme {
	// Neutral light: zinc greys on near-white, a deeper blue accent
	// so the focus ring and "+" read on light surfaces.
	.Graphite = {
		font_family    = "Menlo",
		bg_app         = {0xff, 0xff, 0xff, 255},
		bg_sidebar     = {0xf7, 0xf7, 0xf8, 255},
		bg_panel       = {0xfa, 0xfa, 0xfa, 255},
		bg_elevated    = {0xff, 0xff, 0xff, 255},
		bg_field       = {0xf4, 0xf4, 0xf5, 255},
		hover          = {0x00, 0x00, 0x00, 10},
		selected       = {0x00, 0x00, 0x00, 13},
		text           = {0x18, 0x18, 0x1b, 255},
		text_secondary = {0x52, 0x52, 0x5b, 255},
		text_muted     = {0x52, 0x52, 0x5b, 255},
		text_on_accent = {0xff, 0xff, 0xff, 255},
		border         = {0x00, 0x00, 0x00, 26},
		accent         = {0x20, 0x48, 0x9f, 255},
		dock_accent    = {0x04, 0x50, 0x49, 255},
		dock_bg        = {0xef, 0xfa, 0xf8, 255},
		dock_sel       = {0xd6, 0xf1, 0xec, 255},
		dock_line      = {0xa0, 0xcc, 0xc5, 255},
		atlas_accent   = {0x51, 0x32, 0x85, 255},
		atlas_bg       = {0xf6, 0xf3, 0xfc, 255},
		atlas_sel      = {0xea, 0xe3, 0xfc, 255},
		atlas_line     = {0xc5, 0xb7, 0xe6, 255},
		selection      = {0x25, 0x5e, 0xc6, 29},
		scrim          = {0x00, 0x00, 0x00, 77},
		shadow         = {0x00, 0x00, 0x00, 38},
		running        = {0x02, 0x4e, 0x68, 255},
		waiting        = {0x71, 0x3d, 0x00, 255},
		done           = {0x09, 0x53, 0x2f, 255},
		error          = {0x9e, 0x1f, 0x2b, 255},
		term_selection = {0xd6, 0xe2, 0xfb, 255},
	},
	// Warm light: cream paper, brown-grey ink, terracotta darkened for light.
	.Warm = {
		font_family    = "Menlo",
		bg_app         = {0xfb, 0xf8, 0xf3, 255},
		bg_sidebar     = {0xf5, 0xee, 0xe4, 255},
		bg_panel       = {0xf2, 0xe8, 0xda, 255},
		bg_elevated    = {0xff, 0xfa, 0xf2, 255},
		bg_field       = {0xee, 0xe4, 0xd7, 255},
		hover          = {0x56, 0x26, 0x07, 11},
		selected       = {0xf6, 0xe4, 0xd7, 255},
		text           = {0x2a, 0x22, 0x1b, 255},
		text_secondary = {0x47, 0x39, 0x2c, 255},
		text_muted     = {0x56, 0x49, 0x3c, 255},
		text_on_accent = {0xff, 0xff, 0xff, 255},
		border         = {0xe0, 0xd5, 0xc6, 255},
		accent         = {0x84, 0x36, 0x17, 255},
		dock_accent    = {0x17, 0x4c, 0x3b, 255},
		dock_bg        = {0xf0, 0xfa, 0xf3, 255},
		dock_sel       = {0xdc, 0xef, 0xe4, 255},
		dock_line      = {0xac, 0xcb, 0xbb, 255},
		atlas_accent   = {0x60, 0x32, 0x7c, 255},
		atlas_bg       = {0xfa, 0xf3, 0xfa, 255},
		atlas_sel      = {0xf1, 0xe3, 0xf4, 255},
		atlas_line     = {0xd3, 0xbb, 0xde, 255},
		selection      = {0x9d, 0x45, 0x24, 27},
		scrim          = {0x2a, 0x17, 0x08, 77},
		shadow         = {0x49, 0x21, 0x07, 38},
		running        = {0x1c, 0x4c, 0x65, 255},
		waiting        = {0x70, 0x3e, 0x00, 255},
		done           = {0x36, 0x50, 0x0c, 255},
		error          = {0x94, 0x24, 0x1e, 255},
		term_selection = {0xf0, 0xd8, 0xc8, 255},
	},
	// Ghostty has no built-in light defaults (its light/dark switching needs
	// `theme = light:X,dark:Y` with external themes; src/config/Config.zig).
	// Its default palette is Tomorrow Night (Chris Kempson's Tomorrow theme,
	// github.com/chriskempson/tomorrow-theme), so the light variant is
	// Tomorrow: background #FFFFFF, foreground #4D4D4C,
	// red #C82829, blue #4271AE, purple #8959A8, comment #8E908C. Tomorrow's
	// green #718C00, yellow #EAB700 and aqua #3E999F are too light for text on
	// white (3.9, 1.9, 3.4:1): ANSI 2/3/6 are darker shades of them, the
	// originals (yellow: Solarized's #B58900) are the bright variants.
	.Ghostty = {
		font_family    = "JetBrains Mono",
		bg_app         = {0xff, 0xff, 0xff, 255},
		bg_sidebar     = {0xf2, 0xf5, 0xf9, 255},
		bg_panel       = {0xee, 0xf2, 0xf7, 255},
		bg_elevated    = {0xf9, 0xfb, 0xfd, 255},
		bg_field       = {0xe7, 0xed, 0xf4, 255},
		hover          = {0x12, 0x28, 0x46, 9},
		selected       = {0xe3, 0xea, 0xf4, 255},
		text           = {0x1d, 0x1f, 0x21, 255},
		text_secondary = {0x36, 0x44, 0x55, 255},
		text_muted     = {0x4a, 0x56, 0x68, 255},
		text_on_accent = {0xff, 0xff, 0xff, 255},
		border         = {0xdc, 0xe2, 0xea, 255},
		accent         = {0x26, 0x4f, 0x88, 255},
		dock_accent    = {0x06, 0x51, 0x4a, 255},
		dock_bg        = {0xed, 0xfa, 0xf7, 255},
		dock_sel       = {0xd1, 0xf0, 0xea, 255},
		dock_line      = {0x9a, 0xcd, 0xc5, 255},
		atlas_accent   = {0x55, 0x37, 0x77, 255},
		atlas_bg       = {0xf7, 0xf3, 0xfb, 255},
		atlas_sel      = {0xec, 0xe4, 0xf7, 255},
		atlas_line     = {0xcb, 0xbb, 0xe0, 255},
		selection      = {0x35, 0x5f, 0x9c, 31},
		scrim          = {0x0a, 0x1a, 0x3a, 77},
		shadow         = {0x10, 0x26, 0x42, 38},
		running        = {0x18, 0x56, 0x61, 255},
		waiting        = {0x70, 0x49, 0x00, 255},
		done           = {0x40, 0x54, 0x00, 255},
		error          = {0x9d, 0x21, 0x28, 255},
		term_selection = {0xdb, 0xe7, 0xf7, 255},
	},
	// Study 06 light (ui/deckhand/themes/study06.lua): the same values.
	.Study06 = {
		font_family    = "JetBrains Mono",
		bg_app         = {0xff, 0xff, 0xff, 255},
		bg_sidebar     = {0xf6, 0xf7, 0xf9, 255},
		bg_panel       = {0xf2, 0xf5, 0xfa, 255},
		bg_elevated    = {0xfc, 0xfd, 0xff, 255},
		bg_field       = {0xed, 0xf1, 0xf7, 255},
		hover          = {0x06, 0x17, 0x32, 9},
		selected       = {0xe5, 0xec, 0xfc, 255},
		text           = {0x11, 0x18, 0x27, 255},
		text_secondary = {0x38, 0x46, 0x5c, 255},
		text_muted     = {0x47, 0x54, 0x6a, 255},
		text_on_accent = {0xff, 0xff, 0xff, 255},
		border         = {0xe2, 0xe6, 0xee, 255},
		accent         = {0x17, 0x47, 0xad, 255},
		dock_accent    = {0x00, 0x4f, 0x44, 255},
		dock_bg        = {0xec, 0xfa, 0xf7, 255},
		dock_sel       = {0xd2, 0xf1, 0xea, 255},
		dock_line      = {0x9b, 0xcf, 0xc3, 255},
		atlas_accent   = {0x51, 0x2f, 0x91, 255},
		atlas_bg       = {0xf6, 0xf3, 0xff, 255},
		atlas_sel      = {0xea, 0xe3, 0xff, 255},
		atlas_line     = {0xc8, 0xb9, 0xed, 255},
		selection      = {0x25, 0x63, 0xeb, 32},
		scrim          = {0x07, 0x15, 0x2d, 107},
		shadow         = {0x10, 0x2c, 0x51, 38},
		running        = {0x08, 0x52, 0x65, 255},
		waiting        = {0x70, 0x41, 0x00, 255},
		done           = {0x09, 0x57, 0x3f, 255},
		error          = {0x99, 0x27, 0x1f, 255},
		term_selection = {0xd5, 0xe2, 0xf7, 255},
	},
}

// The active look in the active appearance.
theme :: proc() -> ^Theme {return core.theme_is_light() ? &THEMES_LIGHT[state.settings.theme] : &THEMES[state.settings.theme]}

// Fonts for a look: its terminal family first, then the default chain
// (JetBrains Mono, SF Mono, Menlo); UI text in the system font at the
// chosen text size.
theme_font_config :: proc(th: ^Theme) -> Font_Config {
	@(static) families: [8]string
	n := 0
	families[n] = th.font_family
	n += 1
	for f in DEFAULT_MONO_FAMILIES do if f != th.font_family && n < len(families) {
		families[n] = f
		n += 1
	}
	cfg := font_config
	cfg.mono_families = families[:n]
	cfg.mono_pt = term_text_pt()
	cfg.ui_family = DEFAULT_UI_FAMILY
	size := state.settings.text_size
	if state.settings.theme == .Study06 && size == .Default {
		cfg.ui_pt, cfg.ui_small_pt = 13, 12
	} else {
		cfg.ui_pt, cfg.ui_small_pt = TYPE_UI_PX[size][0], TYPE_UI_PX[size][1]
	}
	return cfg
}

// ---- editor (src/editor*.odin) ----
// Kept in one block: the editor's sizes, and its colours per look. Chrome
// colours the editor shares with the rest (text, accent, selection, status)
// come from Theme above; only syntax and diff colours are its own.

EDITOR_LINE_PAD :: 2 // logical px added to the mono line height
EDITOR_GUTTER_PAD :: SP_3 // left of the line numbers and between them and the text
EDITOR_DIFF_W :: 3 // git change bar in the gutter
EDITOR_TAB_WIDTH :: 4 // columns per tab stop when showing tabs
EDITOR_BAR_H :: 36 // find / replace / go-to bar and the changed-on-disk banner
EDITOR_TOOLBAR_H :: 34 // the editor's own buttons (Save, Undo, Find…) above its text
EDITOR_BREADCRUMBS_H :: 26 // slim breadcrumbs & outline bar below the editor toolbar
EDITOR_FIELD_W :: 280 // find and replace fields
EDITOR_SCROLL_MARGIN :: 3 // lines kept visible above/below the cursor
EDITOR_UNDO_BURST :: 1000 * time.Millisecond // typing within this joins one undo step
EDITOR_DIFF_DELAY :: 250 * time.Millisecond // git gutter recomputed after typing pauses

// ---- Markdown tab (src/markdown_view.odin) ----
// Logical px unless noted. Colours come from Theme (text, accent, border,
// bg_elevated) and the editor's syntax colours for code blocks.
MD_MAX_W :: 860 // the text column's widest
MD_PAD_X :: 32 // either side of the column (narrower windows: SP_4)
MD_PAD_Y :: 24 // above the first block and below the last
MD_BODY_SCALE :: 1.08 // body text against the chrome's UI size
MD_LINE :: 1.45 // line box against the font's own line height
MD_GAP :: 12 // between blocks
MD_GAP_TIGHT :: 4 // between the items of a tight list
MD_HEADING_GAP :: 22 // above a heading (not the first block)
MD_HEADING_SCALE := [7]f32{1, 1.75, 1.4, 1.18, 1.05, 1, 0.92} // h1–h6 against body text
MD_INDENT :: 24 // a list's content
MD_QUOTE_INDENT :: 16 // a block quote's content
MD_QUOTE_BAR :: 3 // its bar
MD_CODE_PAD :: 12 // inside code blocks
MD_CODE_INLINE_PAD :: 3 // around code spans
MD_CELL_PAD :: 8 // inside table cells
MD_CHECK :: 13 // task item boxes
MD_SCROLL_LINE :: 40 // arrow keys and one wheel step

Editor_Colors :: struct {
	syntax:        [Syntax_Token]core.Rgba, // Plain = the text colour
	line_number:   core.Rgba,
	current_line:  core.Rgba, // background of the cursor's line (alpha)
	find_match:    core.Rgba, // other matches (alpha)
	diff_added:    core.Rgba,
	diff_modified: core.Rgba,
	diff_removed:  core.Rgba,
}

EDITOR_COLORS := [core.Theme_Id]Editor_Colors {
	.Graphite = {
		syntax = {
			.Plain = {0xd4, 0xd4, 0xd8, 255}, .Comment = {0x94, 0x99, 0xa6, 255}, .Keyword = {0xc9, 0xa8, 0xed, 255},
			.String = {0x9a, 0xcd, 0x96, 255}, .Escape = {0x7b, 0xc9, 0xce, 255}, .Number = {0xf5, 0xae, 0x79, 255},
			.Constant = {0xf5, 0xae, 0x79, 255}, .Function = {0x93, 0xb5, 0xff, 255}, .Type = {0xea, 0xc3, 0x77, 255},
			.Property = {0xb0, 0xc9, 0xff, 255}, .Attribute = {0xea, 0xc3, 0x77, 255}, .Tag = {0xfa, 0x90, 0x90, 255},
			.Operator = {0xa4, 0xab, 0xba, 255}, .Punctuation = {0xa4, 0xab, 0xba, 255}, .Heading = {0x93, 0xb5, 0xff, 255},
			.Link = {0x7b, 0xc9, 0xce, 255},
		},
		line_number = {0x94, 0x99, 0xa6, 255}, current_line = {255, 255, 255, 8}, find_match = {0xef, 0xbf, 0x7c, 36},
		diff_added = {0x9a, 0xcd, 0x96, 255}, diff_modified = {0x93, 0xb5, 0xff, 255}, diff_removed = {0xfa, 0x90, 0x90, 255},
	},
	.Warm = {
		syntax = {
			.Plain = {0xe0, 0xd6, 0xc8, 255}, .Comment = {0xa6, 0x97, 0x86, 255}, .Keyword = {0xde, 0xa7, 0xbb, 255},
			.String = {0xb6, 0xc9, 0x78, 255}, .Escape = {0x95, 0xcd, 0xb7, 255}, .Number = {0xf8, 0xaa, 0x73, 255},
			.Constant = {0xf8, 0xaa, 0x73, 255}, .Function = {0x98, 0xc5, 0xec, 255}, .Type = {0xf1, 0xc1, 0x6a, 255},
			.Property = {0xb3, 0xd3, 0xec, 255}, .Attribute = {0xf1, 0xc1, 0x6a, 255}, .Tag = {0xf3, 0x8f, 0x79, 255},
			.Operator = {0xb6, 0xa8, 0x95, 255}, .Punctuation = {0xb6, 0xa8, 0x95, 255}, .Heading = {0x98, 0xc5, 0xec, 255},
			.Link = {0x95, 0xcd, 0xb7, 255},
		},
		line_number = {0xa6, 0x97, 0x86, 255}, current_line = {255, 240, 220, 8}, find_match = {0xef, 0xbf, 0x7c, 36},
		diff_added = {0xb6, 0xc9, 0x78, 255}, diff_modified = {0x98, 0xc5, 0xec, 255}, diff_removed = {0xf3, 0x8f, 0x79, 255},
	},
	.Ghostty = {
		syntax = {
			.Plain = {0xff, 0xff, 0xff, 255}, .Comment = {0xb3, 0xbb, 0xc7, 255}, .Keyword = {0xc9, 0xaa, 0xde, 255},
			.String = {0xc6, 0xcd, 0x7a, 255}, .Escape = {0x91, 0xce, 0xc6, 255}, .Number = {0xe8, 0xa5, 0x79, 255},
			.Constant = {0xe8, 0xa5, 0x79, 255}, .Function = {0x9b, 0xc4, 0xf1, 255}, .Type = {0xf0, 0xc6, 0x74, 255},
			.Property = {0xb2, 0xcf, 0xed, 255}, .Attribute = {0xf0, 0xc6, 0x74, 255}, .Tag = {0xf6, 0x97, 0x98, 255},
			.Operator = {0xae, 0xb6, 0xc4, 255}, .Punctuation = {0xae, 0xb6, 0xc4, 255}, .Heading = {0x9b, 0xc4, 0xf1, 255},
			.Link = {0x91, 0xce, 0xc6, 255},
		},
		line_number = {0xb3, 0xbb, 0xc7, 255}, current_line = {255, 255, 255, 8}, find_match = {0xef, 0xbf, 0x7c, 36},
		diff_added = {0xc6, 0xcd, 0x7a, 255}, diff_modified = {0x9b, 0xc4, 0xf1, 255}, diff_removed = {0xf6, 0x97, 0x98, 255},
	},
	// Study 06 (the Lua window's default look, ui/deckhand/themes/study06.lua): the same values.
	.Study06 = {
		syntax = {
			.Plain = {0xdd, 0xe3, 0xec, 255}, .Comment = {0x93, 0x9f, 0xb2, 255}, .Keyword = {0xca, 0xb6, 0xff, 255},
			.String = {0x7b, 0xdc, 0xc0, 255}, .Escape = {0x6f, 0xc8, 0xd8, 255}, .Number = {0xe3, 0xa0, 0x6b, 255},
			.Constant = {0xe3, 0xa0, 0x6b, 255}, .Function = {0x98, 0xc3, 0xff, 255}, .Type = {0xef, 0xbf, 0x7c, 255},
			.Property = {0xb8, 0xd6, 0xff, 255}, .Attribute = {0xef, 0xbf, 0x7c, 255}, .Tag = {0xfa, 0x8e, 0x94, 255},
			.Operator = {0xa0, 0xac, 0xbd, 255}, .Punctuation = {0xa0, 0xac, 0xbd, 255}, .Heading = {0x98, 0xc3, 0xff, 255},
			.Link = {0x6f, 0xc8, 0xd8, 255},
		},
		line_number = {0x93, 0x9f, 0xb2, 255}, current_line = {255, 255, 255, 8}, find_match = {0xef, 0xbf, 0x7c, 36},
		diff_added = {0x7b, 0xdc, 0xc0, 255}, diff_modified = {0x98, 0xc3, 0xff, 255}, diff_removed = {0xfa, 0x8e, 0x94, 255},
	},
}

// The light variant of each look's editor colours (contrast at least 4.5:1
// against the light background for code, like the light terminal palettes).
EDITOR_COLORS_LIGHT := [core.Theme_Id]Editor_Colors {
	.Graphite = {
		syntax = {
			.Plain = {0x27, 0x27, 0x2a, 255}, .Comment = {0x52, 0x54, 0x63, 255}, .Keyword = {0x70, 0x2d, 0xa9, 255},
			.String = {0x24, 0x63, 0x20, 255}, .Escape = {0x07, 0x5e, 0x69, 255}, .Number = {0x97, 0x3f, 0x05, 255},
			.Constant = {0x97, 0x3f, 0x05, 255}, .Function = {0x21, 0x4e, 0xc0, 255}, .Type = {0x76, 0x47, 0x00, 255},
			.Property = {0x18, 0x44, 0xbd, 255}, .Attribute = {0x76, 0x47, 0x00, 255}, .Tag = {0xa7, 0x1a, 0x24, 255},
			.Operator = {0x4b, 0x4c, 0x56, 255}, .Punctuation = {0x4b, 0x4c, 0x56, 255}, .Heading = {0x21, 0x4e, 0xc0, 255},
			.Link = {0x07, 0x5e, 0x69, 255},
		},
		line_number = {0x52, 0x54, 0x63, 255}, current_line = {0, 0, 0, 10}, find_match = {0xdd, 0xa0, 0x18, 41},
		diff_added = {0x24, 0x63, 0x20, 255}, diff_modified = {0x21, 0x4e, 0xc0, 255}, diff_removed = {0xa7, 0x1a, 0x24, 255},
	},
	.Warm = {
		syntax = {
			.Plain = {0x3b, 0x32, 0x2a, 255}, .Comment = {0x61, 0x52, 0x42, 255}, .Keyword = {0x85, 0x35, 0x56, 255},
			.String = {0x43, 0x5c, 0x17, 255}, .Escape = {0x24, 0x5c, 0x4d, 255}, .Number = {0x99, 0x3e, 0x20, 255},
			.Constant = {0x99, 0x3e, 0x20, 255}, .Function = {0x26, 0x4e, 0x78, 255}, .Type = {0x75, 0x49, 0x00, 255},
			.Property = {0x26, 0x4e, 0x78, 255}, .Attribute = {0x75, 0x49, 0x00, 255}, .Tag = {0x9d, 0x30, 0x24, 255},
			.Operator = {0x56, 0x4a, 0x3f, 255}, .Punctuation = {0x56, 0x4a, 0x3f, 255}, .Heading = {0x26, 0x4e, 0x78, 255},
			.Link = {0x24, 0x5c, 0x4d, 255},
		},
		line_number = {0x61, 0x52, 0x42, 255}, current_line = {60, 40, 20, 10}, find_match = {0xdd, 0xa0, 0x18, 41},
		diff_added = {0x43, 0x5c, 0x17, 255}, diff_modified = {0x26, 0x4e, 0x78, 255}, diff_removed = {0x9d, 0x30, 0x24, 255},
	},
	.Ghostty = {
		syntax = {
			.Plain = {0x4d, 0x4d, 0x4c, 255}, .Comment = {0x58, 0x61, 0x71, 255}, .Keyword = {0x75, 0x45, 0x89, 255},
			.String = {0x47, 0x5d, 0x05, 255}, .Escape = {0x21, 0x63, 0x6a, 255}, .Number = {0x9a, 0x49, 0x07, 255},
			.Constant = {0x9a, 0x49, 0x07, 255}, .Function = {0x31, 0x5c, 0x97, 255}, .Type = {0x78, 0x53, 0x00, 255},
			.Property = {0x2d, 0x5a, 0x8d, 255}, .Attribute = {0x78, 0x53, 0x00, 255}, .Tag = {0xb0, 0x27, 0x2a, 255},
			.Operator = {0x53, 0x5b, 0x67, 255}, .Punctuation = {0x53, 0x5b, 0x67, 255}, .Heading = {0x31, 0x5c, 0x97, 255},
			.Link = {0x21, 0x63, 0x6a, 255},
		},
		line_number = {0x58, 0x61, 0x71, 255}, current_line = {0, 0, 0, 10}, find_match = {0xdd, 0xa0, 0x18, 41},
		diff_added = {0x47, 0x5d, 0x05, 255}, diff_modified = {0x31, 0x5c, 0x97, 255}, diff_removed = {0xb0, 0x27, 0x2a, 255},
	},
	// Study 06 light (ui/deckhand/themes/study06.lua): the same values.
	.Study06 = {
		syntax = {
			.Plain = {0x26, 0x2b, 0x33, 255}, .Comment = {0x55, 0x5f, 0x72, 255}, .Keyword = {0x61, 0x34, 0x9f, 255},
			.String = {0x12, 0x67, 0x3f, 255}, .Escape = {0x09, 0x5f, 0x74, 255}, .Number = {0x96, 0x3f, 0x07, 255},
			.Constant = {0x96, 0x3f, 0x07, 255}, .Function = {0x21, 0x56, 0xb4, 255}, .Type = {0x79, 0x51, 0x00, 255},
			.Property = {0x19, 0x48, 0xa0, 255}, .Attribute = {0x79, 0x51, 0x00, 255}, .Tag = {0xa8, 0x2b, 0x20, 255},
			.Operator = {0x4e, 0x57, 0x67, 255}, .Punctuation = {0x4e, 0x57, 0x67, 255}, .Heading = {0x21, 0x56, 0xb4, 255},
			.Link = {0x09, 0x5f, 0x74, 255},
		},
		line_number = {0x55, 0x5f, 0x72, 255}, current_line = {0, 0, 0, 10}, find_match = {0xdd, 0xa0, 0x18, 41},
		diff_added = {0x12, 0x67, 0x3f, 255}, diff_modified = {0x21, 0x56, 0xb4, 255}, diff_removed = {0xa8, 0x2b, 0x20, 255},
	},
}

editor_colors :: proc() -> ^Editor_Colors {
	return core.theme_is_light() ? &EDITOR_COLORS_LIGHT[state.settings.theme] : &EDITOR_COLORS[state.settings.theme]
}

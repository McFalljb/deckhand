// The shipped shortcuts (`keys.json`) and what each does, by menu. A panel cannot read files, so this is a
// copy: settings.test.ts holds it to `keys.json`, and the labels to the window's own table of actions.

/** The keys of the Explorer's list, which are fixed: they are its own while it has the keyboard. */
export const LIST_KEYS = [
  ["Open, or look at a file", "enter", "space"],
  ["Open to the side", "cmd-enter"],
  ["Open, or go to the folder it is in", "cmd-down", "cmd-up"],
  ["New file", "cmd-n"],
  ["Rename", "f2"],
  ["Duplicate", "cmd-d"],
  ["Move to Trash", "cmd-backspace"],
  ["Copy path, or relative path", "alt-cmd-c", "shift-alt-cmd-c"],
  ["Undo, or redo", "cmd-z", "shift-cmd-z"],
  ["The menu of a row", "shift-f10"],
];

/** Those of the list of changes; the diff of the one that is shown has the last, and `EDITOR_KEYS`' next and previous change. */
export const CHANGE_KEYS = [
  ["Next file", "j", "down"],
  ["Previous file", "k", "up"],
  ["Stage or unstage", "space"],
  ["Show it again", "enter"],
  ["Commit what is staged", "cmd-enter"],
  ["In the diff: open the file there", "o"],
];

/** @type {[string, [import("deckhand").ActionId, string, string][]][]} */
export const SHORTCUTS = [
  [
    "View",
    [
      ["palette", "Search or run a command", "cmd-k"],
      ["shortcuts", "Keyboard shortcuts", "cmd-/"],
      ["toggle_left", "Toggle left column", "cmd-b"],
      ["toggle_right", "Toggle right panels", "alt-cmd-b"],
      ["attention_view", "Toggle Attention view", "alt-cmd-."],
      ["deck_view", "Toggle Deck view", "shift-cmd-\\"],
    ],
  ],
  [
    "Projects",
    [
      ["filter", "Filter projects and sessions", "alt-shift-cmd-f"],
      ["open_folder", "Open in IDE…", "cmd-o"],
    ],
  ],
  [
    "Sessions",
    [
      ["new_menu", "New…", "cmd-n"],
      ["new_session", "New session", "shift-cmd-n"],
      ["peek_next_needing_you", "Peek at next needing you", "ctrl-alt-cmd-a"],
      ["next_needing_you", "Next needing you", "alt-cmd-a"],
      ["prev_needing_you", "Previous needing you", "alt-shift-cmd-a"],
      ["mark_all_read", "Mark all sessions as read", "alt-shift-cmd-u"],
      ["next_session", "Next session", "alt-cmd-down"],
      ["prev_session", "Previous session", "alt-cmd-up"],
      ["session_1", "Go to open session 1", "alt-cmd-1"],
      ["session_2", "Go to open session 2", "alt-cmd-2"],
      ["session_3", "Go to open session 3", "alt-cmd-3"],
      ["session_4", "Go to open session 4", "alt-cmd-4"],
      ["session_5", "Go to open session 5", "alt-cmd-5"],
      ["session_6", "Go to open session 6", "alt-cmd-6"],
      ["recent_session", "Recent session", "alt-cmd-`"],
      ["least_recent_session", "Least recent session", "alt-shift-cmd-`"],
      ["mark_unread", "Mark as unread", "shift-cmd-u"],
    ],
  ],
  [
    "Tabs",
    [
      ["new_shell_tab", "New shell tab", "cmd-t"],
      ["new_claude_tab", "New Claude tab", "alt-cmd-t"],
      ["close_tab", "Close tab", "cmd-w"],
      ["reopen_closed_tab", "Reopen closed tab", "shift-cmd-t"],
      ["tab_1", "Tab 1", "cmd-1"],
      ["tab_2", "Tab 2", "cmd-2"],
      ["tab_3", "Tab 3", "cmd-3"],
      ["tab_4", "Tab 4", "cmd-4"],
      ["tab_5", "Tab 5", "cmd-5"],
      ["tab_6", "Tab 6", "cmd-6"],
      ["tab_7", "Tab 7", "cmd-7"],
      ["tab_8", "Tab 8", "cmd-8"],
      ["tab_9", "Tab 9", "cmd-9"],
      ["next_tab", "Next tab", "shift-cmd-]"],
      ["prev_tab", "Previous tab", "shift-cmd-["],
      ["recent_tab", "Last used tab", "ctrl-tab"],
    ],
  ],
  [
    "Panes",
    [
      ["split_right", "Split pane right", "cmd-d"],
      ["split_down", "Split pane down", "shift-cmd-d"],
      ["close_pane", "Close pane (its tabs stay)", "shift-cmd-w"],
      ["zoom_pane", "Zoom pane", "shift-cmd-enter"],
      ["focus_pane_left", "Focus pane left", "ctrl-cmd-left"],
      ["move_tab_left", "Move tab to the pane left", "ctrl-shift-cmd-left"],
      ["focus_pane_right", "Focus pane right", "ctrl-cmd-right"],
      ["move_tab_right", "Move tab to the pane right", "ctrl-shift-cmd-right"],
      ["focus_pane_up", "Focus pane up", "ctrl-cmd-up"],
      ["move_tab_up", "Move tab to the pane above", "ctrl-shift-cmd-up"],
      ["focus_pane_down", "Focus pane down", "ctrl-cmd-down"],
      ["move_tab_down", "Move tab to the pane below", "ctrl-shift-cmd-down"],
    ],
  ],
  [
    "Files",
    [
      ["open_file", "Open file…", "cmd-p"],
      ["show_files", "Files", "shift-cmd-e"],
      ["search_project", "Search in project…", "shift-cmd-f"],
      ["search_next", "Next search result", "f4"],
      ["search_prev", "Previous search result", "shift-f4"],
      ["replace_project", "Replace in project…", "shift-cmd-h"],
    ],
  ],
  [
    "Editor",
    [
      ["markdown_preview", "Markdown preview", "shift-cmd-v"],
      ["save_file", "Save", "cmd-s"],
      ["save_all", "Save all", "alt-cmd-s"],
      ["find_in_file", "Find in file", "cmd-f"],
      ["find_replace", "Find and replace…", "alt-cmd-f"],
      ["find_next", "Find next", "cmd-g"],
      ["find_prev", "Find previous", "shift-cmd-g"],
      ["goto_symbol", "Go to symbol…", "shift-cmd-o"],
      ["go_back", "Go back", "ctrl--"],
      ["go_forward", "Go forward", "ctrl-shift--"],
      ["goto_line", "Go to line…", "cmd-l"],
      ["select_all_occurrences", "Select all occurrences", "shift-cmd-l"],
    ],
  ],
  [
    "Terminal",
    [
      ["term_prev_prompt", "Previous prompt", "shift-cmd-up"],
      ["term_next_prompt", "Next prompt", "shift-cmd-down"],
    ],
  ],
  [
    "Atlas",
    [
      ["toggle_agent", "Toggle Atlas", "cmd-j"],
    ],
  ],
  [
    "Appearance",
    [
      ["text_bigger", "Bigger text", "cmd-+"],
      ["text_smaller", "Smaller text", "cmd--"],
      ["text_reset", "Actual text size", "cmd-0"],
    ],
  ],
  [
    "Settings",
    [
      ["settings", "Settings…", "cmd-,"],
    ],
  ],
  [
    "Deckhand",
    [
      ["quit", "Quit Deckhand", "cmd-q"],
      ["inspect_ui", "Inspect UI", "alt-cmd-u"],
    ],
  ],
];

/**
 * The keys an editor has while the caret is in its text, whatever the shortcuts above have them for. Not in
 * `keys.json`: a copy of `COMMANDS` in deckhand-kit's code/mod.rs, held to it by settings.test.ts.
 * @type {[import("deckhand").ActionId, string, string][]}
 */
export const EDITOR_KEYS = [
  ["toggle_wrap", "Toggle soft wrap", "alt-z"],
  ["next_change", "Next change", "alt-f5"],
  ["prev_change", "Previous change", "alt-shift-f5"],
  ["select_next_occurrence", "Select next occurrence", "cmd-d"],
  ["add_cursor_above", "Add cursor above", "alt-cmd-up"],
  ["add_cursor_below", "Add cursor below", "alt-cmd-down"],
  ["expand_selection", "Expand selection", "ctrl-shift-cmd-right"],
  ["shrink_selection", "Shrink selection", "ctrl-shift-cmd-left"],
  ["goto_bracket", "Go to matching bracket", "shift-cmd-\\"],
  ["toggle_comment", "Toggle comment", "cmd-/"],
  ["toggle_block_comment", "Toggle block comment", "alt-cmd-/"],
  ["move_line_up", "Move line up", "alt-up"],
  ["move_line_down", "Move line down", "alt-down"],
  ["duplicate_line_up", "Duplicate line up", "alt-shift-up"],
  ["duplicate_line_down", "Duplicate line down", "alt-shift-down"],
  ["delete_line", "Delete line", "shift-cmd-k"],
  ["join_lines", "Join lines", "ctrl-j"],
  ["indent_lines", "Indent", "cmd-]"],
  ["outdent_lines", "Outdent", "cmd-["],
  ["fold", "Fold", "alt-cmd-["],
  ["unfold", "Unfold", "alt-cmd-]"],
];

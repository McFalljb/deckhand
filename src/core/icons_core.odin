package core

// From src/icons.odin: the core uses these, the window keeps
// the rest of that file.

Icon :: enum u8 {
	None,
	Search, // magnifier
	Compose, // square and pencil: new chat
	Plus,
	Chevron_Down,
	Sidebar_Left, // a window with its left column (filled while shown)
	Sidebar_Left_On,
	Sidebar_Right,
	Sidebar_Right_On,
	Sliders, // settings
	Close,
	More, // three dots
	Check,
	// the Files tab's header (ui_files.odin)
	New_File, // a page and a plus
	New_Folder, // a folder and a plus
	Collapse_All, // a box with a minus
	Refresh, // a circular arrow
	Reveal, // a folder with an arrow out of it
	// the left column: what a row is (ui_sidebar.odin), the tree and sort controls
	Folder, // a project (and its sessions)
	Chat, // a speech bubble: a chat, outside any project
	Chevron_Right, // a folded tree row or section
	Sort, // two arrows, up and down
	Branch, // a git branch: two commits on a line, a third off it (the Files tab's checkout switcher)
	// the bell (ui_bell.odin)
	Bell, // the notification centre
	Alert, // a triangle with "!": an error, pi exited
	Clock, // a job (the bell; the left column's Jobs tab)
	Play, // a triangle: run now
	Pause, // two bars: pause
	Info, // a ring with an "i": a session's info (ui_sidebar.odin)
	// which agent a session runs (sidebar.odin: HARNESSES): its real logo (logos.odin), in its
	// own colours; the plain glyphs stay as the fallback for a harness without one
	Logo_Pi,
	Logo_Claude,
	Harness_Pi, // "π": a bar on two legs
	Harness_Claude, // a six-pointed asterisk
	Harness_Codex, // a prompt: a chevron and an underscore
	// status marks (agent_status.odin Status_Mark; ui.odin status_mark_el), in a MARK box
	Mark_Idle, // a quiet small dot
	Mark_Exited, // a faint dot
	Mark_Working, // a quarter-and-a-bit arc on a faint track, turned by the element's step
	Mark_Progress, // a ring with a pie inside, filled to the element's percent
	Mark_Waiting, // hourglass
	Mark_Permission, // a shield
	Mark_Question, // "?"
	Mark_Auth, // a lock
	Mark_Done, // a check
	Mark_Error, // "!"
	Eye, // an eye: Peek (ui_peek.odin)
	Deck, // four cards, two by two: the Deck view (ui_deck.odin)
	// the Files tree's rows (file_kinds.odin: file_kind_icon); .Folder and .Branch (git files) too
	Folder_Open, // a folder with its front flap tipped open
	File, // a page with a folded corner
	File_Code, // "</>"
	File_Doc, // a page with lines of text
	File_Config, // braces
	File_Image, // a frame with a hill and a sun
	File_Shell, // a terminal: a box with a prompt
	File_Package, // a box (a cube)
	File_Env, // a key
	File_Binary, // an archive box: a lid and a handle
	File_Agent, // a four-pointed sparkle
	Eye_Off, // an eye struck through: the Files tab's ignored files hidden
	Harness_Agy, // Antigravity: an arch (an "A" without its bar) over a short base line
	Harness_Copilot, // Copilot: a twin-lens visor / flight glyph
	Anchor, // Dry Docks
	Atlas, // four-point star
	Stop, // end execution, never pause recurrence
	Trash,
	Mark_Offline, // broken link
	Skipper, // Deckhand's small mark
	Deckhand, // the app tile
}

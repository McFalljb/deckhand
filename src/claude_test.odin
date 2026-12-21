package main

// What the window's tests need of a stand-in pi and claude; Claude Code tabs are tested in the core
// (src/core/claude_test.odin).

// The tests' stand-ins (DECKHAND_CMD, DECKHAND_CLAUDE_CMD: `sleep`, a shell line) count as an installed
// pi and claude, whatever this machine has: unit tests run outside test mode, so the real lookup
// reads the PATH and HOME (no claude on a CI runner). A test that checks the lookup sets its own.
stand_in_installed :: proc() -> bool {return true}

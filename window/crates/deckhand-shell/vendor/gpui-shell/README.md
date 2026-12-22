# gpui-shell (vendored, patched)

`gpui-shell` 1.1.0 from crates.io (<https://github.com/longbridge/gpui-kit>, Apache-2.0), without its
binary, integration tests and `src/tests`. Every change is marked `DECKHAND`; `src/engine/quickjs/embed.rs`
is ours. Upstream has no way to do what Deckhand needs of a runtime that runs third-party mods:

- a heap ceiling, and time budgets of the host's choosing, per runtime;
- applications and shared libraries loaded from memory (hash-checked bytes, never a file);
- a restricted runtime: no window, keymap, clipboard, URL, theme, focus, storage, file, process or
  network natives, by an allowlist;
- props for a root view, a call from the host into a script, and an error callback.

To take a new upstream version: copy its `src`, then apply `git diff` of this folder against the last one.

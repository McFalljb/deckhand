# gpui-shell (vendored, patched)

`gpui-shell` 1.1.0 from crates.io (<https://github.com/longbridge/gpui-kit>, Apache-2.0), without its
binary, integration tests and `src/tests`. Every change is marked `DECKHAND`; `src/engine/quickjs/embed.rs`
is ours. Upstream has no way to do what Deckhand needs of a runtime that runs third-party mods:

- a heap ceiling, and time budgets of the host's choosing, per runtime;
- applications and shared libraries loaded from memory (hash-checked bytes, never a file);
- a restricted runtime: no window, keymap, clipboard, URL, theme, focus, storage, file, process or
  network natives, by an allowlist;
- props for a root view, a call from the host into a script, and an error callback;
- a budget for what one call passes from a script to Rust, and encoded text in the script's own heap;
- no native that keeps a script's text for it: a host's functions are arrows over one native call;
- whether a script runs in the handler of something the user did (`in_user_gesture`), which an action a
  script dispatches itself, or a component's callback that no press or key brought about, is not;
- elements with an id that a scene script of Deckhand's can find (`observe_named_elements`), off in an ordinary run;
- one report for one overrun of a time budget, and no timer shorter than a frame.

And without what Deckhand never runs, which only cost build time and size:

- the compiler to machine code (`quickjs-jit-runtime`, with Cranelift): scripts run in the QuickJS interpreter. With
  the compiler a first draw took 200 to 500 ms longer, and a panel's drawing was slower even when warm;
- the clients behind `fetch` and `WebSocket` (`reqwest`, `tungstenite`): the window grants no script the network, so
  both only ever refused, and still do, before anything else;
- `src/host.rs` and `src/host/`, the command line that runs, packs and downloads applications;
- `crypto.subtle` and the rest of WebCrypto (`src/engine/quickjs/standard/crypto.rs` has what the types declare).

To take a new upstream version: copy its `src`, then apply `git diff` of this folder against the last one.

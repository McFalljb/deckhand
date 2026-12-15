# Wave 4 screenshot matrix

From this worktree's root on a Mac with screen recording permission, Chrome in `/Applications`, Node 22+, Python 3.11+, the normal build tools and **already installed** `web/node_modules`:

```sh
# Baseline: run on the capture commit (22b8e9a7 plus test instrumentation).
DECKHAND_NO_CEF=1 ./build.sh && tests/scripts/polish-capture.sh before
# Candidate: run on the later commit, including the same harness.
DECKHAND_NO_CEF=1 ./build.sh && tests/scripts/polish-capture.sh after
```

On a fresh build repeat just `tests/scripts/polish-capture.sh before` or `... after`. Use `after --preview --platform web --screen picker settings` for a subset in `build/polish-preview` without updating the report. The optional scene `./build.sh scenes polish-capture` runs a full preview; it is manual, not in `--all` or `--changed`. Run one capture at a time.

Full output: `~/Documents/Deckhand-UX-Review/polish-report/{before,after}/manifest.json` and `{native,web,phone}/<screen>__<theme>-<mode>__<size>.png`. The manifest is the authoritative list; `size` is the logical device/window size, `width` and `height` are actual PNG pixels. The keyboard scenario shrinks the content viewport, not the device. `before` checks the UI source against 22b8e9a7 excluding the two hook files; `after` records HEAD, so commit the candidate first. Compare by relative `file`, not capture order. Screenshots stay out of Git.

- `fixtures.py` builds fictional Harbor selector snapshots from the repository's W09–11/W15 test examples and Settings registry. Change the matrix and example records here, not in the renderer. Settings subpages are selected by their real navigation intents. A changed selector, key, tab ID or display label may require updating the fixtures.
- `capture.py` expands `tests/scripts/polish-capture.txt` into an isolated `DECKHAND_SCRIPT` scene. `scene_views FILE` replaces named JSON selectors at the window's Lua input, not the core state; `scene_views clear` restores normal projection. This is compiled only with test hooks. No mouse or keyboard automation outside the app. `shot` raises the window without focus. The fake pi is a transcript piped to a real terminal, the shell is local, and the editor and diff use a throwaway Git project under `build/`. Claude, Codex, Crew, schedules, remote links and notifications are data, not processes. The loading frame keeps the native live diff behind the simulated refresh. The failed-edit examples are a refused skill read on Mac and a refused document edit on web.
- `chrome.mjs` bundles `page.tsx` against the checkout. The windowless host runs the bundled Lua and returns `ui.full` after replaying local intents. The browser renders it through `Shell` → `UiTreeHost` → `Renderer`, feeding fixture data into xterm and the editor. This is a file page with a temporary profile, no server, no pairing, no command transport and no network requests. The authorized answer example is synthetic; the phone shows the actual Mac-only guidance. Setup and the tool editor are native-only; web Settings includes the host-only views. Browser large text scales chrome to 115% without resizing terminal/editor text; native uses chrome size Large.
- Phone captures use Chrome's local DevTools pipe, 3× pixels, touch and orientation overrides, safe-area overrides when supported (see `insets`), and a resized viewport for the keyboard. This tests layout, not an actual iOS keyboard, hardware gestures, command delivery, authority or reconnection. Check those separately on real devices.

The run fails on missing shots or nodes, host diagnostics, browser errors or wrong pixel sizes. For scene failures look at the reported script line and `build/shots/matrix-*`; a missing PNG can mean screen recording permission was denied. Never use a release binary or real agent profile.

## IDE comparisons

For the focused IDE pass the baseline is `3d8cbac3` plus this harness. Use the
same command with `before` there and `after` on the candidate, one platform at
a time (`native`, `web`, `phone`):

```sh
tests/scripts/polish-capture.sh after --preview --platform native --screen \
  ide-empty ide-folder ide-nested ide-file ide-multi ide-rename ide-new-file \
  ide-new-folder ide-trash ide-drop ide-batch ide-filter ide-no-results ide-pending \
  ide-editor ide-tabs ide-markdown ide-source ide-outline ide-split ide-changes \
  ide-offline ide-130 ide-150
```

Compact has an open-document list, not the desktop Explorer or splits. Offline
simulates a browser reconnect. The 130/150 fixtures scale the browser root font;
native exact scales are covered by `explorer_selection_bounds` (Settings stops at
Large). The focused preview checks production sources against its baseline, not
the new failing-first unit tests. Copy `build/polish-preview/manifest.json` with
each platform's PNGs before running the next command.

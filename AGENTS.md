# Deckhand: notes for coding agents

Deckhand is a native macOS desk for coding agents: it runs pi, Claude Code and Codex in tabs
beside shells, an editor, browser tabs and files. The core is Odin (`src/core/`, the session holder
in `src/holder/`, the CLI in `tools/deckhand-cli/`); the window is Rust on GPUI (`window/`), with its
panels in JavaScript (`window/defaults/`); mods and `deckhand do` run in a QuickJS-NG sandbox
(`src/js_sandbox/`, `tools/deckhand-mod-host/`); the browser client is TypeScript (`web/`); agent
integrations are in `integrations/`.

## Where things are

- [README.md](README.md): what Deckhand is, and the table of every doc in `docs/`.
- [docs/DEVELOPING.md](docs/DEVELOPING.md): requirements, building, source map, architecture,
  releases. [docs/TESTING.md](docs/TESTING.md): test layers, scenes, CI.
- [docs/PROTOCOL.md](docs/PROTOCOL.md): wire commands and events. [docs/UI-API.md](docs/UI-API.md):
  the window's files, panels and views. [window/defaults/AGENTS.md](window/defaults/AGENTS.md): how
  to change them.
- [CONTRIBUTING.md](CONTRIBUTING.md): pull request rules. [SECURITY.md](SECURITY.md): reporting.
- `docs/CLAUDE-TABS.md` is the design doc for Claude Code tabs, not instructions for agents.

## Build and test

- **Build:** while working `./build.sh debug` (seconds after a change); `./build.sh` is the slow, optimized
  one (`./build.sh run` builds and runs it). On a Mac where nix's `clang`/`ld`
  come before Xcode's on `PATH`, run `PATH=/usr/bin:$PATH ./build.sh ...`: the build expects
  `clang` from the Xcode command line tools ([Requirements](docs/DEVELOPING.md#requirements)). That
  `PATH` makes `python3` Apple's 3.9; scenes whose fakes need `tomllib` want a Homebrew `python3`
  (3.11+) first.
- **The window:** `window/rust-toolchain.toml` pins Rust; the scripts use your `cargo` if it is that
  version, else devbox's. Run cargo through them, not by hand (`cargo test -p CRATE` compiles the
  dependencies again): `python3 tests/window.py CRATE [--only TEXT]`, and for the rest
  `python3 scripts/window_cargo.py clippy -p CRATE`.
- **Panels, themes, keys, layout:** the default build (`build/Deckhand.app`) reads the copy of
  `window/defaults/` in its bundle, so an edit there shows only after `./build.sh`; it reloads on
  save only your overrides, in `~/Library/Application Support/Deckhand/ui/` (same file names; they
  win over the bundled ones). To edit the checkout's `window/defaults/` live, run a bare build
  (`DECKHAND_NO_CEF=1 ./build.sh run`, no browser tabs): it reads and watches both folders. Look at
  the result (`build/deckhand shot --panel NAME out.png`, dark and light); don't rebuild or run
  suites for each visual edit. If the view stays unchanged, look for `<name>.error` beside the file
  or run `deckhand check`: a bad file leaves the last good one showing.
- **Targeted checks while iterating (prefer these over full suites during edits and fix rounds):**
  - What you changed, in one command: `./build.sh test --changed` (since `main`; `--changed HEAD`: not
    committed yet)
  - Core Odin tests: `python3 tests/unit.py --only name1,name2` (add `--no-build` to
    rerun without rebuilding; `--build-only --package src/core` to compile only)
  - Window: `python3 tests/window.py --changed`, or the crate you touched (above); `cd window/defaults && bun test && bun run
    typecheck`; `node scripts/check-ui-kit.mjs` (panels) and `node scripts/check-native-kit.mjs`
    (Rust screens; under a second, no build)
  - JavaScript sandbox: `odin test src/js_sandbox -out:build/js-sandbox-tests`
  - CLI: `odin test tools/deckhand-cli -out:build/deckhand-cli-tests -define:ODIN_TEST_THREADS=1 -define:ODIN_TEST_TRACK_MEMORY=false`
  - Pi integration: `scripts/test-js.sh pi` (clears outer `DECKHAND_*`/`PI_*` env and uses a short
    `/tmp` `TMPDIR` for macOS Unix sockets)
  - Web / formal / single scene: `cd web && npm run check` · `cd tests/formal && npm test` ·
    `./build.sh scenes <NAME>` (`--list` shows what `--changed` selects)
- **Before integration / PR merge:** run `./build.sh test` (or let CI run the full sharded matrix
  if your change is narrowly scoped and verified with targeted checks + guards),
  `./build.sh scenes --changed` for app/scene changes, and `cd web && npm run check` for `web/`.
  See [What to run](docs/TESTING.md#what-to-run).
- **Never run `paid` scenes** (they start a real pi against paid models), and never start a real
  `pi`, `claude` or `codex` from a test.

## Testing expectations

- Keep invariants in production code first (O(1) write-site assertions + `*_check()` beside the
  owning state, run automatically in tests and simulations).
- Test observable contracts (wire JSON, commands, files, UI) rather than mocks of internals: extend
  `tests/cmd/`, `tests/authority/`, `tests/command-codec/` or `tests/formal/` before
  adding a new runner, prove a bug fix fails before the fix, and prune subsumed examples in the
  same commit. See [Testing practices](docs/TESTING.md#testing-practices) for the full 6-layer
  playbook (exhaustive small-scope DFS/BFS, `always`/`sometimes` counters, SMT/Quint, `fast-check`).

## Repo rules & CI guards (from CONTRIBUTING.md and DEVELOPING.md)

- **One change per PR.** User-visible changes update `docs/GUIDE.md` (and wire commands update
  `docs/GUIDE.md` or `docs/PROTOCOL.md`) in the same branch; verify with
  `python3 scripts/check-docs-coverage.py`
  ([Contributing](docs/DEVELOPING.md#contributing)).
- **Caller authority:** branch on the caller for authority; never rewrite a result's content
  because a browser is attached, except to withhold secrets and tokens the caller can't answer.
- **CI guards to keep green** (all run inside `./build.sh test`):
  - Map every new source file in `tests/scenes.txt` (`python3 -B tests/scenes.py --check-map`).
  - `src/core` must not import window code (`scripts/check-core-boundary.sh`).
  - Every env read must name a known variable; test knobs go through `hook_env` (`scripts/check-env-reads.py`).
  - Window UI & themes: `scripts/check-ui-kit.mjs` (panels are built from the design system),
    `scripts/check-native-kit.mjs` (so are the native screens, below),
    `scripts/check-ui-parity.py`, `scripts/check-docs-coverage.py`, `tools/theme-sync.py --check`
    (after a theme change, run it without `--check`).
  - Tests must only stop processes they started — no bare `pkill`/`killall` (`scripts/check-scoped-kills.py`).
- **Native screens** (`window/src`, `window/crates/*`) are built only from `deckhand-kit` pieces and
  theme tokens (`cx.kit().spacing()`, `typography()`, `radius_md()`, `palette()`): no `px(12.)`,
  `.p_2()`, `.text_sm()` or `rgb(0x…)`.
  - The piece you need doesn't exist? Add it to `deckhand-kit` first, with an entry in
    `window/defaults/panels/kit_gallery/`; never build it by hand in a screen.
  - `node scripts/check-native-kit.mjs` fails on a new raw value (`--list` shows every one there is).
    When you removed some, run it with `--update-baseline`; never raise
    `tests/native-kit-baseline.json` by hand.
  - Only where a token cannot be right (geometry, not looks), end that line with
    `// kit-lint-allow: no-raw-size (<why>)`, or `no-raw-color`.
- **Holder & wire schema:** any change to `src/holder`, `src/holderwire` or `src/trust` needs a
  `HOLDER_REV` bump (`scripts/check-holder-rev.sh`). Before 1.0, the window/core command and state
  lists may shrink by deliberately re-cutting `schema/released-v1.json` (`docs/DEVELOPING.md`); the
  holder handshake (`schema/released-holder.json`) stays frozen.

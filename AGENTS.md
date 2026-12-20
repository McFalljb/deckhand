# Deckhand: notes for coding agents

Deckhand is a native macOS desk for coding agents: it runs pi, Claude Code and Codex in tabs
beside shells, an editor, browser tabs and files. The app is Odin (`src/`, core in `src/core/`,
CLI in `tools/deckhand-cli/`); the programmable UI is Lua (`ui/`, runtime in `src/uilua/` and
`src/lua_sandbox/`); the browser client is TypeScript (`web/`); agent integrations are in
`integrations/`.

## Where things are

- [README.md](README.md): what Deckhand is, and the table of every doc in `docs/`.
- [docs/DEVELOPING.md](docs/DEVELOPING.md): requirements, building, source map, architecture,
  releases. [docs/TESTING.md](docs/TESTING.md): test layers, scenes, CI.
- [docs/PROTOCOL.md](docs/PROTOCOL.md): wire commands and events. [docs/UI-API.md](docs/UI-API.md):
  Lua UI contract (`ui/api.lua`).
- [CONTRIBUTING.md](CONTRIBUTING.md): pull request rules. [SECURITY.md](SECURITY.md): reporting.
- `docs/CLAUDE-TABS.md` is the design doc for Claude Code tabs, not instructions for agents.

## Build and test

- **Build:** `./build.sh` (`./build.sh run` to build and run). On a Mac where nix's `clang`/`ld`
  come before Xcode's on `PATH`, run `PATH=/usr/bin:$PATH ./build.sh ...`: the build expects
  `clang` from the Xcode command line tools ([Requirements](docs/DEVELOPING.md#requirements)). That
  `PATH` makes `python3` Apple's 3.9; scenes whose fakes need `tomllib` want a Homebrew `python3`
  (3.11+) first.
- **Lua UI iteration:** hot-reload the watched development copy and inspect the result. Don't
  rebuild, regenerate fixtures or run suites for each visual edit. If the preview stays unchanged,
  check **Edit UI → Problems**: a rejected edit leaves the previous UI visible.
- **Targeted checks while iterating (prefer these over full suites during edits and fix rounds):**
  - Core / window Odin tests: `python3 tests/unit.py --only name1,name2` (add `--no-build` to
    rerun without rebuilding; `--build-only --package src/core` to compile only core tests)
  - Lua UI / sandbox: `odin test src/uilua -out:build/uilua-tests` · `odin test src/lua_sandbox -out:build/lua-sandbox-tests`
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
  `tests/cmd/`, `tests/ui/`, `tests/authority/`, `tests/command-codec/` or `tests/formal/` before
  adding a new runner, prove a bug fix fails before the fix, and prune subsumed examples in the
  same commit. See [Testing practices](docs/TESTING.md#testing-practices) for the full 6-layer
  playbook (exhaustive small-scope DFS/BFS, `always`/`sometimes` counters, SMT/Quint, `fast-check`).

## Repo rules & CI guards (from CONTRIBUTING.md and DEVELOPING.md)

- **One change per PR.** User-visible changes update `docs/GUIDE.md` (and wire commands update
  `docs/GUIDE.md` or `docs/PROTOCOL.md`) in the same branch; verify with
  `python3 tests/unit.py --only docs_cover_actions_and_commands`
  ([Contributing](docs/DEVELOPING.md#contributing)).
- **Caller authority:** branch on the caller for authority; never rewrite a result's content
  because a browser is attached, except to withhold secrets and tokens the caller can't answer.
- **CI guards to keep green** (all run inside `./build.sh test`):
  - Map every new source file in `tests/scenes.txt` (`python3 -B tests/scenes.py --check-map`).
  - `src/core` must not import window code (`scripts/check-core-boundary.sh`).
  - Every env read must name a known variable; test knobs go through `hook_env` (`scripts/check-env-reads.py`).
  - Window UI & themes: `scripts/check-ui-do.sh` (no fire-and-forget `ui_do()` for mutating
    commands), `scripts/check-ui-text.sh`, `scripts/check-ui-parity.py`, `tools/theme-sync.py --check`.
  - Tests must only stop processes they started — no bare `pkill`/`killall` (`scripts/check-scoped-kills.py`).
- **Holder & wire schema:** any change to `src/holder`, `src/holderwire` or `src/trust` needs a
  `HOLDER_REV` bump (`scripts/check-holder-rev.sh`). Before 1.0, the window/core command and state
  lists may shrink by deliberately re-cutting `schema/released-v1.json` (`docs/DEVELOPING.md`); the
  holder handshake (`schema/released-holder.json`) stays frozen.

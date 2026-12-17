# Deckhand: notes for coding agents

Deckhand is a native macOS desk for coding agents: it runs pi, Claude Code and Codex in tabs
beside shells, an editor, browser tabs and files. The app is Odin (`src/`, the core in
`src/core/`); the browser client is TypeScript (`web/`); agent integrations are in `integrations/`.

## Where things are

- [README.md](README.md): what Deckhand is, and the table of every doc in `docs/`.
- [docs/DEVELOPING.md](docs/DEVELOPING.md): requirements, building, the source map, architecture,
  releases. [docs/TESTING.md](docs/TESTING.md): test layers, scenes, CI.
- [CONTRIBUTING.md](CONTRIBUTING.md): pull request rules. [SECURITY.md](SECURITY.md): reporting.
- `docs/CLAUDE-TABS.md` is the design doc for Claude Code tabs, not instructions for agents.

## Build and test

- Build: `./build.sh` (`./build.sh run` to build and run). On a Mac where nix's `clang`/`ld` come
  before Xcode's on `PATH`, run `PATH=/usr/bin:$PATH ./build.sh ...`: the build expects `clang`
  from the Xcode command line tools ([Requirements](docs/DEVELOPING.md#requirements)).
  That `PATH` makes `python3` Apple's 3.9; scenes whose fakes need `tomllib` want a Homebrew
  `python3` (3.11+) first.
- During Lua presentation work, hot-reload the watched development copy and inspect the result.
  Don’t rebuild, regenerate fixtures or run suites for each visual edit. If the preview stays
  unchanged, check **Edit UI → Problems**: a rejected edit leaves the previous UI visible.
- For behavior or reload changes, run the relevant contract checks. Before integration, run
  `./build.sh test`, `./build.sh scenes --changed` for app/scene changes, and `cd web && npm run check`
  for `web/`. See [What to run](docs/TESTING.md#what-to-run).
- Never run scenes in the `paid` tier (they start a real pi against paid models), and never start
  a real `pi`, `claude` or `codex` from a test.

## Verification & testing rules

1. **Put invariants in production code first.** Pair O(1) write-site assertions with a `*_check()`
   beside the owning state. Run it automatically in tests and simulations.
2. **Prove before sampling; sample before exemplifying.** Sweep small domains or use Z3 (SMT) for
   bounds, arithmetic and bit-packing. Prefer round-trips, idempotence, unchanged state on refusal
   or agreement with a simple reference model to dozens of examples.
3. **Test observable contracts.** Use the real command, wire, file or UI, not mocks that mirror
   internals. Assert what a user can do, not incidental copy, styling, layout or widget paths.
   Keep geometry checks where bounds, hit targets or scrolling are the behavior.
4. **Specify before testing.** State the requirement or invariant from the docs or bug report before
   reading internals. Extend an existing check first. Show it fails on the bug or a deliberate fault.
5. **Pair `always` with `sometimes`.** In properties, fuzzers and simulations, assert safety at each
   step and count hits to prove hard branches, refusals and recovery actually ran.
6. **Exhaust small state machines before mocking.** In compiled code enumerate all sequences over
   2–3 objects to depth 2–4. Run `*_check()` and compare with a tiny reference twin after each step.
7. **Bind formal specs to CI.** Model one aspect of concurrency or crash recovery (~100–250 lines)
   using observable events. Replay Quint ITF traces or validate real traces in CI. No unbound specs.
8. **Use metamorphic relations and resource counters.** For UI and search, prefer toggle-off
   identity, monotonicity, subset or permutation laws and exact counts to brittle snapshots.
9. **Shrink and prune.** Pin only minimal reproductions. Delete subsumed examples in the same
   commit once equivalent fault detection is shown at the same blocking tier on the same platforms.
   Never weaken bounds or quarantine failures. Report footprint, runtime and faults caught as trends,
   not quotas. See [Testing practices](docs/TESTING.md#testing-practices).

## Rules (from CONTRIBUTING.md and DEVELOPING.md)

- One change per pull request; a bug fix comes with a test that failed before the fix.
- A user-visible change updates `docs/GUIDE.md` in the same branch; a unit test checks that every
  action, menu item and command is documented ([Contributing](docs/DEVELOPING.md#contributing)).
- Branch on the caller for authority; never rewrite a result's content because a browser is attached, except to withhold secrets and tokens the caller can't answer.
- `src/core` must not import window code (`scripts/check-core-boundary.sh`).
- A change to `src/holder`, `src/holderwire` or `src/trust` needs a `HOLDER_REV` bump.
- Before 1.0, the window/core command and state lists may shrink by deliberately re-cutting
  `schema/released-v1.json` (docs/DEVELOPING.md). The holder handshake (`schema/released-holder.json`) stays frozen.

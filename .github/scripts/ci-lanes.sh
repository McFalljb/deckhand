#!/usr/bin/env bash
# ci.yml's lanes: which parts of CI the changed files need (native, core, window, crates, web, pi, cef, formal, rust,
# rules), written to $GITHUB_OUTPUT by the `paths` job, for which all others wait: a Mac that starts only to find that it
# isn't needed is one less for the others. On a pull request what changed is what it changes, and on a push to v2's trunk
# all since the last push there whose run was green. (Not since the push before: its run may have failed, or was
# cancelled by this one, and nobody would look at its files again.) Other pushes and manual runs get every lane
# (pi=false: the pi job runs on native).
# RUST_ONLY=true (a manual run with rust_only): only rust, rules and formal. NOTHING=true: none.
# Env: GITHUB_EVENT_NAME, GITHUB_REF, GITHUB_REPOSITORY, RUST_ONLY, NOTHING, BASE (the pull request's base sha),
# GH_TOKEN (on a push to v2's trunk), RUNNER_TEMP, GITHUB_OUTPUT.
set -euo pipefail
native=true core=true window=true crates=true web=true pi=false cef=true formal=true rust=true rules=true
if [[ "${NOTHING:-}" == true ]]; then
  native=false core=false window=false crates=false web=false cef=false formal=false rust=false rules=false
elif [[ "${RUST_ONLY:-}" == true ]]; then
  native=false core=false window=false crates=false web=false cef=false
elif [[ "$GITHUB_EVENT_NAME" == pull_request || "$GITHUB_EVENT_NAME:${GITHUB_REF:-}" == push:refs/heads/feat/rust-core ]]; then
  native=false core=false window=false crates=false web=false pi=false cef=false formal=false rust=false rules=false
  # GitHub's pull_request checkout is a synthetic merge commit (HEAD^1 = base, HEAD^2 = PR head),
  # so HEAD^1 is always present at fetch-depth: 2 even when main advances past event.base.sha.
  # No rename detection so both paths of a move are considered.
  diff_base=""
  if [[ "$GITHUB_EVENT_NAME" == push ]]; then
    BASE=$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/ci.yml/runs?branch=feat/rust-core&event=push&status=success&per_page=1" --jq '.workflow_runs[0].head_sha // ""' || true)
    if [[ -n "$BASE" ]] && git fetch --no-tags --depth=1 origin "$BASE" >/dev/null 2>&1; then diff_base="$BASE"; fi
  elif git rev-parse --verify HEAD^2 >/dev/null 2>&1; then
    diff_base="HEAD^1"
  elif git rev-parse --verify "${BASE}^{commit}" >/dev/null 2>&1 || git fetch --no-tags --depth=1 origin "$BASE" >/dev/null 2>&1; then
    diff_base="$BASE"
  fi
  if [[ -n "$diff_base" ]] && git diff --name-only -z --no-renames "$diff_base" HEAD > "$RUNNER_TEMP/paths" && [[ -s "$RUNNER_TEMP/paths" ]]; then
    while IFS= read -r -d '' path; do
      case "$path" in
        window/crates/deckhand-browser/*|src/core/browser*|src/native/cef*|src/native/browser_*|vendor/cef*|tests/web/*|tests/scripts/browser*|scripts/bundle-app.sh|scripts/fetch-cef.sh|scripts/sign.sh|scripts/entitlements/*|build.sh|.github/*) cef=true ;;
      esac
      case "$path" in
        tests/formal/*|schema/smt/*|schema/v2/*|src/core/commands.odin|src/core/command_table.odin|src/core/command_schema.odin|src/core/memory_index.odin|src/core/tool_calls.odin|src/core/machine_mirror.odin|src/core/machines.odin|src/core/safety_dial.odin|src/core/scope.odin|src/core/window_link.odin|src/core/ledger*.odin|src/core/pending_proposals.odin|src/core/holder_client.odin|src/core/holder_successor.odin|src/holder/*|src/trust/*|window/crates/deckhand-core-client/*|.github/workflows/ci.yml) formal=true ;;
      esac
      # the window's own sources, and what its build and tests read outside window/. `crates` is the second
      # part of its tests (tests/window.py): no crate there uses the window itself, its shell or a panel, so
      # a change to only those leaves that part out (tests/window_test.py keeps this true); main runs all
      case "$path" in
        schema/smt/*|schema/holder-v2.json) ;; # (only crates/ and tests/formal/ read these)
        window/defaults/themes/*) window=true crates=true ;;
        window/src/*|window/defaults/*|window/crates/deckhand-shell/src/*|tests/scripts/*.txt) window=true ;;
        window/*|schema/*|assets/icon/*|src/native/*|src/js_sandbox/*|src/syntax/*|src/core/ui_view*|src/core/ui_palette.odin|src/core/commands.odin|src/core/command_table.odin|src/core/mod_caller.odin|src/core/persist.odin|vendor/cef/*|vendor/libghostty-vt/*|vendor/tree-sitter/*|tests/credential-paths/*|tests/framed-wire/*|tests/vt-corpus/*|tests/fake-app/*|crates/deckhand-fake-app/*|tests/window.py|scripts/window_cargo.py|scripts/linker/*|devbox.json|devbox.lock|.github/*) window=true crates=true ;;
      esac
      # the root workspace, and what its build and tests read outside crates/
      case "$path" in
        crates/*|Cargo.toml|Cargo.lock|.cargo/*|.config/nextest.toml|clippy.toml|deny.toml|rust-toolchain.toml|rustfmt.toml|devbox.*|scripts/check-rust*|scripts/rust_source.py|scripts/check-ci.py|scripts/check-window-rows.py|tests/check-rust*|scripts/check-linked-libs.sh|tests/check-linked-libs-test.sh|tests/linux-systemd-check.sh|window/link/*|schema/*|vendor/*|src/js_sandbox/*|docs/plans/rust-core-rewrite.md|tests/agy-sqlite/*|tests/authority/*|tests/codex-zst/*|tests/credential-paths/*|tests/fixtures.lock|tests/import-v1/*|tests/job-notes/*|tests/markdown/*|tests/readonly-corpus/*|tests/vt-corpus/*|.github/*) rust=true rules=true ;;
        window/*|docs/plans/rust-core-*|docs/plans/v1-*|scripts/*parity*|tests/parity/*) rules=true ;;
      esac
      # the core that the web client's tests talk to (`deckhand-sim stand-in`, and Pi's link to it over a socket:
      # `deckhand-bridge`): the crates it is built from, and what cargo builds them by (tests/window_test.py keeps this true)
      case "$path" in
        crates/deckhand-activity/*|crates/deckhand-sim/*|crates/deckhand-client/*|crates/deckhand-core/*|crates/deckhand-docs/*|crates/deckhand-engine/*|crates/deckhand-files/*|crates/deckhand-harness/*|crates/deckhand-holder/*|crates/deckhand-holder-wire/*|crates/deckhand-launch/*|crates/deckhand-ledger/*|crates/deckhand-memory/*|crates/deckhand-os/*|crates/deckhand-policy/*|crates/deckhand-protocol/*|crates/deckhand-release/*|crates/deckhand-settings/*|crates/deckhand-syntax/*|crates/deckhand-terminal/*|crates/deckhand-trust/*|crates/deckhand-workspace/*|crates/ghostty-sys/*|Cargo.toml|Cargo.lock|.cargo/*|rust-toolchain.toml) web=true ;;
      esac
      case "$path" in
        # a crate that the window is built with too (its lockfile names it) starts the window's tests. Not the app's scenes, nor
        # anything of v1's core, which has none of them
        crates/*) crate=${path#crates/}; if grep -qx "name = \"${crate%%/*}\"" window/Cargo.lock; then window=true crates=true; fi ;;
        Cargo.toml|.cargo/*) window=true crates=true ;; # what those crates inherit, and cargo's settings in window/
        Cargo.lock|.config/nextest.toml|clippy.toml|deny.toml|rust-toolchain.toml|rustfmt.toml|scripts/check-rust*|scripts/rust_source.py|scripts/check-ci.py|scripts/check-window-rows.py|tests/check-rust*|tests/linux-systemd-check.sh) ;;
        # what only v2 has: nothing of v1's, of the app or its scenes reads it (tests/changed.py: V2)
        schema/v2/*) web=true ;; # (the page's types and Pi's, and what the panels' tests check)
        schema/smt/*|schema/holder-v2.json|tests/fixtures.lock|tests/import-v1/*|tests/readonly-corpus/*|tests/parity/*|scripts/check-parity.py|scripts/parity_inventory.py) ;;
        docs/GUIDE.md|docs/PROTOCOL.md) native=true core=true ;;
        docs/*|README.md|CONTRIBUTING.md|SECURITY.md|AGENTS.md|CLAUDE.md|LICENSE) ;;
        web/*) web=true ;;
        # Pi's link shares the page's, and its types and its tests with the real core run in the web job
        integrations/pi/lib/core/*|integrations/pi/test/core/*|integrations/pi/tsconfig.json) pi=true web=true ;;
        integrations/pi/*) pi=true ;;
        tests/formal/traces/*) formal=true; native=true core=true ;;
        tests/formal/*) formal=true ;;
        # the app, but nothing the core, the CLI or their tests read (tests/window_test.py keeps this true)
        window/*) native=true ;;
        *) native=true core=true ;;
      esac
    done < "$RUNNER_TEMP/paths"
    # Native changes can alter the web protocol; pi/JS tests run in the ubuntu pi job.
    if [[ "$native" == true ]]; then web=true; fi
  else
    echo "::warning::paths: could not compute what changed (diff_base=${diff_base:-none}); falling back to all lanes"
    native=true core=true window=true crates=true web=true cef=true formal=true rust=true rules=true
  fi
fi
printf 'native=%s\ncore=%s\nwindow=%s\ncrates=%s\nweb=%s\npi=%s\ncef=%s\nformal=%s\nrust=%s\nrules=%s\n' "$native" "$core" "$window" "$crates" "$web" "$pi" "$cef" "$formal" "$rust" "$rules" | tee -a "$GITHUB_OUTPUT"

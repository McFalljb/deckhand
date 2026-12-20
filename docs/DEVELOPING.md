# Developing Deckhand

How to build Deckhand, how the code is laid out, how test mode works and how a release is made.
Users start with the [README](../README.md) and the [user guide](GUIDE.md); the wire protocol is in
[PROTOCOL.md](PROTOCOL.md), the tests in [TESTING.md](TESTING.md).

## Contents

1. [Requirements](#requirements)
2. [Building and running](#building-and-running) ([the rename](#the-rename), [code signing](#code-signing), [the Linux core](#building-the-linux-core), [the browser client](#the-browser-client))
3. [Rebuilding libghostty-vt](#rebuilding-libghostty-vt)
4. [Pinned versions](#pinned-versions)
5. [Releases](#releases) ([the Linux tarball](#the-linux-tarball), [update signing](#update-signing))
6. [Contributing](#contributing)
7. [Architecture](#architecture) ([the programmable UI](#the-programmable-ui))
8. [Looks](#looks)
9. [Test mode and scenes](#test-mode-and-scenes)

## Requirements

macOS 14 or later on Apple silicon (arm64), [Odin](https://odin-lang.org/) `dev-2026-09`, and
`clang` from the Xcode command line tools. Intel Macs can build Deckhand, but without browser
tabs: CEF is wired up for arm64 only. Node 22.18 or later runs the pi integration's tests
(`./build.sh test` skips them without `node`) and builds the browser client
([below](#the-browser-client)). The test runners need `python3`; macOS's 3.9 will do, except for
the `codex` scene, whose fake Codex reads TOML (`tomllib`, Python 3.11 or later: the scene takes
the first `python3` on `PATH` that has it, else Homebrew's). To run what you build you need at least one coding
agent on your login shell's `PATH`: [pi](https://pi.dev) 1.4.0 or newer (Atlas and jobs need pi),
Claude Code 2.1.295 or newer, or Codex 0.163.0 or newer. The pi integration and the Claude Code
plugin ship with Deckhand (`integrations/`); Codex gets its hooks and tools per run
([HARNESSES.md](HARNESSES.md)).

The build does **not** need Zig: libghostty-vt comes prebuilt from `vendor/libghostty-vt/`. Zig is
only needed to [rebuild that library](#rebuilding-libghostty-vt).

## Building and running

```sh
git clone --recursive https://github.com/McFalljb/deckhand.git
cd deckhand
./build.sh            # release build: build/Deckhand.app and build/deckhand (first build downloads CEF, ~135 MB)
./build.sh run        # build and run
./build.sh test       # every unit layer (TESTING.md)
build/deckhand [DIR]  # optional DIR: open a new pi chat there on start
```

In a clone made without `--recursive`, run `git submodule update --init` (`build.sh` does this
itself when sokol-odin is missing).

`./build.sh` fetches the pinned [CEF](https://bitbucket.org/chromiumembedded/cef) build
(`vendor/cef/VERSION`) with `scripts/fetch-cef.sh`, checks its checksum, keeps it in
`~/Library/Caches/deckhand/cef` and lays out `build/Deckhand.app` around it, with
`Contents/Helpers/Deckhand Core.app` inside ([Processes](#processes)). `build/deckhand` is a small
wrapper that runs the bundle's binary directly, so arguments, the environment and stdio pass
through (`build/pi-desk` is the same wrapper under the old name). `DECKHAND_NO_CEF=1 ./build.sh`
builds without browser tabs and without the download.

On its first run `build.sh` also compiles the sokol C libraries, Clay (from the pinned
`vendor/clay/clay.h` into `build/clay-odin/`, next to a copy of the submodule's Odin bindings), the
CoreText text backend and stb_truetype. `src/` imports `build/clay-odin`, so `odin test src` and
the editor's Odin tooling need one `./build.sh` first. (The submodule's prebuilt macOS `clay.a`
targets macOS 15, so it is not used.) The core's C libraries are compiled from `vendor/` into
`build/`: zstd's decoder (it reads Codex's compressed rollouts) by `scripts/build-zstd.sh` from
`vendor/zstd/zstddeclib.c` (zstd's own single-file decoder, generated from a release:
`vendor/zstd/VERSION`) into `build/zstd/libzstddec.a`, which `src/zstd` links; and SQLite (to read
Antigravity's conversation list, read only) by `scripts/build-sqlite.sh` from the amalgamation in
`vendor/sqlite/` (`vendor/sqlite/VERSION`) into `build/sqlite/libsqlite3.a`, which `src/sqlite`
links (never the system's libsqlite3; its only way to open a file is read only and immutable).
`scripts/build-tree-sitter.sh` builds `build/ts.a` from `vendor/tree-sitter/` on macOS and Linux.
`build.sh` and `tests/unit.py` run these scripts, and so must anything that runs `odin build` or `odin
test` on `src/core`, `src/coremain` or `src` by hand (`odin check` does not need them).

Odin has no incremental builds, so every `./build.sh` compiles everything again. The compiles
don't depend on one another, so `build.sh` runs them at once in a job pool: the window, the core
(holder and `deckhand-core-serve`), the CLI, the mod host, and the minimum-macOS probe. Each job's
log is `build/jobs/NAME.log`, and a failed job's log is printed. Each binary is built beside its
place (`build/.NAME.new`, the window's `build/.deckhand-app.new`), and the whole set is renamed in
only once every job has passed, the minimum-macOS check included. A failed build leaves the last
good set, never a new core beside an old window, and a running holder keeps its file (a rename,
never a rewrite in place). Ctrl-C stops every job's whole process tree. A release build (`-o:speed`, one LLVM
module per package, which runs on one core) takes about as long as the window's own compile, ~1.5–2
min on an M3 Pro; the last line prints each job's seconds. Debug and test builds also pass
`ODIN_MODULE_PER_FILE` (`-internal-module-per-file`, an undocumented Odin flag: one LLVM module per
file, so LLVM uses every core); `./build.sh debug` takes ~20–25 s. Release builds never use that
flag. It was verified on Odin dev-2026-09; check it again whenever `ODIN_VERSION` is bumped.

The minimum macOS is 14.0 (`MACOS_MIN` in `build.sh`). `scripts/check-minos.sh` checks it twice:
on every native library Odin links, and after bundling on every Mach-O in `Deckhand.app`, CEF
included. Anything newer fails the build. Deckhand has not yet run on a real macOS 14 machine.

### The rename

Deckhand was called pi-desk. Deckhand 0.1.6 and older update only to a bundle with the old bundle
id and the old signature format, so the rename takes two releases:

- **0.2.0, the bridge** (it also carries the core/window split). Every name is Deckhand's (`DECKHAND_*` variables and test hooks,
  `tools/deckhand-cli/`, `.deckhand/apps.json`, `~/Library/Caches/deckhand/cef`,
  `~/.config/deckhand/update.key`, `TERM_PROGRAM=Deckhand`), and the old ones still work
  (`src/core/env_names.odin` lists them):
  - Variables Deckhand sets in Claude tabs, app tabs and job runs are set under both names
    (`DECKHAND_SOCKET` and `PI_DESK_SOCKET`…), never in pi tabs. Readers take the new name first,
    then the old.
  - Scrubs drop an explicit list of Deckhand's names, never every `DECKHAND_` variable, so your own
    `DECKHAND_SIGN_IDENTITY` reaches a shell tab.
  - The bundle keeps `Contents/MacOS/deckhand-cli` and a link `pi-desk-cli -> deckhand-cli`
    (older and held Claude tabs run it by that path), and the plugin keeps `bin/pi-desk`.
  - The data dir is `~/Library/Application Support/Deckhand` if it exists, else `…/pi-desk`, where
    every older install keeps its data. `.deckhand/apps.json` is read first, else
    `.pi-desk/apps.json`.
  - The bundle id stayed `dev.pi-desk.app` (through 0.25.0) and releases were signed in the v2
    format (`pi-desk update v2`), but the updater also accepts `dev.deckhand.app` and v3
    (`deckhand update v3`), so 0.2.0 and newer can take the flip.
- **The flip (done: the release after 0.25.0).** The bundle id is `dev.deckhand.app`
  (`scripts/bundle-app.sh`, the CEF helpers `dev.deckhand.app.helper*`; `build.sh`'s bare binary;
  `UPDATE_BUNDLE_ID` in `src/core/update_core.odin`), and `scripts/release.sh` asserts it and
  signs the app's zip v3 (`build/update-sign`'s default; `--v2` makes the old format). The updater
  still accepts `dev.pi-desk.app` (`UPDATE_BUNDLE_ID_PREV`), so a rollback to a pre-flip release
  installs. `WINDOW_IDS` in `src/trust/trust.odin` has both ids (`HOLDER_REV` 10): from this
  release on, a core and holder accept both windows. A pre-flip core (0.25.0 and older:
  `WINDOW_IDS` is `dev.pi-desk.app` alone) refuses the new window (`Wrong_Identity`), so:
  - The in-app updater (Restart to update) ends the old core itself: it hands the live terminals
    to the session holder with a successor secret, the relaunch helper gives it to the new app's
    window, and that window's core adopts them. Nothing is asked.
  - A manual upgrade (a DMG, Homebrew, a reinstall) over a pre-flip core that is still running
    finds that core on `core.sock`, refusing. The window then offers a one-time **Restart
    Background Core** (`core_offer_restart` in `src/main.odin`), but only when the refusal is the
    identifier one (`core_refused_identity`), `core_peer_check` passed that process (this user,
    `dev.deckhand.core`'s code) and it is the one process holding `core.lock`, a `Deckhand
    Core.app`'s `deckhand-core-serve` (`lock_holder_restartable_core`, `src/core/lock_holder.odin`).
    Confirmed: SIGTERM (its clean stop hands the sessions to the holder), SIGKILL after 20 s,
    each signal only after the process is checked again (`lock_holder_core_stop`); then the new
    core starts and adopts the sessions. Not Now, or anything not verified, leaves the alert it
    had before: run the sessions in Deckhand itself, or Quit. No other process is ever signalled.

  The core's notification click opens `dev.deckhand.app`, else `dev.pi-desk.app`. At a core's start on
  macOS (`data_dir_migrate` in `src/core/platform.odin`; never in a test build running a script
  without `DECKHAND_DATA_DIR`, so a dev run never touches a real home), a real `…/pi-desk` folder with no
  `…/Deckhand` is renamed to `…/Deckhand` and a link `pi-desk -> Deckhand` takes its place:
  safe with a running core and holder (an open unix socket survives the rename; the runtime dir,
  `core.sock`, `core/<v>/` and kept tabs' `DECKHAND_SOCKET` resolve through the link), and an
  older build reads through it. `data_dir_pick` takes the link as the new folder, and
  `core_collect` keeps a `core/<v>/` that a process started before the move names by the old
  path. What the move did (or why it failed) is in `core.log`, and in `window.log` too (the
  window moves it before that log opens: `data_dir_migrate_note`). Linux is
  unchanged. macOS asks once more for notifications and privacy grants (the DR's identifier
  changed, same certificate). Deckhand 0.1.6 and older can't take the flip: they update to 0.2.0
  first, or are reinstalled by hand. `dev.pi-desk.app` leaves `WINDOW_IDS` (with a `HOLDER_REV`
  bump) when the alias period ends.
- **Later (planned for three releases after 0.2.0; 0.5.0 still does both):** the old names stop
  being set and shipped (`PI_DESK_*` in tabs, `pi-desk-cli`, `bin/pi-desk`, `build/pi-desk`).
  Reading them stays.

Some names keep the old product's name for good: the instance guard's look for a running
`pi-desk.app` (and its `$TMPDIR/pi-desk-<uid>` sockets), the old Atlas prompt starters it
recognises, the titles cache's format line and the user's own `~/pi-desk` main folder.

### Code signing

Every build is signed with one identity: `SIGN_IDENTITY_DEFAULT` in `scripts/sign.sh`, which
`build.sh`, `scripts/bundle-app.sh` and `scripts/release.sh` share. It is a self-signed
certificate, **"Deckhand Self-Signed"**, in your login keychain. Make it once per Mac:

```sh
scripts/make-signing-identity.sh   # RSA key + 10-year codeSigning certificate, imported for codesign
```

The key stays in the keychain. The certificate is not trusted and need not be: `codesign` signs
with it all the same, and nothing asks for an admin password. `DECKHAND_SIGN_IDENTITY=…` overrides
the identity for one build. The default lives in the script, not the environment, because shells
Deckhand starts drop `DECKHAND_*` from the login environment (`src/core/login_env.odin`).

**Why.** macOS keeps privacy grants (Desktop, Documents, Downloads, camera, microphone) per
*designated requirement* (DR). Ad hoc, the DR is the build's CDHash, so every rebuild and update
asks again. With the certificate it is the identifier plus the certificate's hash, the same for
every build:

```sh
codesign -dr - build/Deckhand.app
# designated => identifier "dev.deckhand.app" and certificate leaf = H"<the certificate's SHA-1>"
```

Signing goes inside out, with no `--deep` and no hardened runtime: the CEF framework's libraries
and the framework (only when the pin or the identity changed: `build/.cef-signed-as`), the five
helpers, `deckhand-cli`, `Deckhand Core.app` (its binaries with identifier `dev.deckhand.core`,
then the bundle), then the app. No DR is written by hand.

- **Not in the keychain** (a CI runner, another Mac): `build.sh` signs ad hoc with a loud warning.
  `DECKHAND_SIGN_IDENTITY=-` signs ad hoc on purpose, without it.
- **A release** never falls back to ad hoc: `scripts/release.sh` stops if the identity is missing.
  `DECKHAND_SIGN_IDENTITY=- scripts/release.sh …` makes an ad-hoc release on purpose.
- **Another Mac** has its own certificate unless you export it from Keychain Access (`.p12`) and
  import it there. Never commit it.
- **A locked login keychain** (over ssh): `security unlock-keychain` first, or sign ad hoc.
- **An Apple Developer ID later** is one line: `SIGN_IDENTITY_DEFAULT="Developer ID Application:
  NAME (TEAMID)"`. `release.sh` then signs with the hardened runtime, a timestamp and
  `scripts/entitlements/`, and notarizes when `APPLE_ID` and the rest are set. The DR changes once,
  so macOS asks for grants once more at that update.

**Trust checks follow the signer** (`src/trust`, [design §5.4](plans/background-core.md#54-until-the-developer-id)).
Each process reads its own signature once (`trust.own_signature`) and picks a mode:

| Own signature | A peer must have |
|---|---|
| ad hoc (`DECKHAND_SIGN_IDENTITY=-`, CI) | the same user and the expected identifier |
| Deckhand Self-Signed | the expected identifier and the same certificate leaf hash |
| a Developer ID | the Apple anchor and Team ID, the hardened runtime, no `get-task-allow` |

A peer's code is read through the audit token saved at accept (`trust.peer_dr_check`). The window
and the core check each other, the core checks the holder at every attach, the launcher checks the
detached process before it sends the environment, and the holder's keeper checks a re-exec'd image.
Under the self-signed identity this stops other users, stale sockets, stray binaries and code
signed by anyone else, but not a program of yours: it can sign with the same key, and without the
hardened runtime it can load a library into Deckhand. The hardened runtime stays off until the
Developer ID, because library validation compares Team IDs and a self-signed certificate has none
(a self-signed program under it can't load the self-signed CEF framework). `sign-dr`
(`tests/scripts/sign-dr.sh`) checks the real signatures.

The updater checks a new bundle's signature (`codesign --verify --deep --strict`), bundle id,
version and the CDHash its Ed25519 `.sig` names, not who signed it. So an ad-hoc install updates to
a self-signed release like to any other.

### Building the Linux core

The core (`src/coremain`, the `core` package) also builds for Linux, so a Linux machine can run
sessions for a Mac's window ([design §10.4](plans/background-core.md#104-m6-in-prs), M6-L1). It
ships since 0.3.0 as the release's Linux x86_64 tarball ([below](#the-linux-tarball)), which a Mac
installs over SSH (Settings › Machines; removing it:
[GUIDE.md](GUIDE.md#removing-deckhands-core-from-a-machine)). To build and try it by hand on Linux
(Odin `dev-2026-09`, clang):

```sh
mkdir -p build && scripts/build-zstd.sh   # the zstd decoder the core links (vendor/zstd, cc)
scripts/build-sqlite.sh                   # SQLite the core links, read only (vendor/sqlite, cc)
odin build src/coremain -out:build/deckhand-core-serve -o:speed
odin build src/holder -out:build/deckhand-core -o:speed   # the session holder, beside it
build/deckhand-core-serve serve --run ~/.local/state/deckhand/run --data ~/.local/share/deckhand
python3 tests/linux-core-smoke.py build/deckhand-core-serve   # test mode in a temp dir: hello, get_state, a shell tab
python3 tests/linux-holder-smoke.py build/deckhand-core-serve # a shell outlives SIGTERM and kill -9 of the core
build/deckhand-core-serve install --data ~/.local/share/deckhand   # the binary and the systemd user unit (below)
tests/linux-systemd-check.sh build/deckhand-core-serve   # install under a fake HOME; systemd-analyze verify
```

- **systemd** (M6-L2, `src/core/launch_linux.odin`, `src/core/systemd_unit.odin`): `install`
  copies the binary, and the session holder `deckhand-core` beside it, to
  `~/.local/share/deckhand/core/<version>-<sha12>/` (a release's `DECKHAND_VERSION`, else `dev`; the sha of the pair; with the CLI and the integrations found beside it: [the Linux tarball](#the-linux-tarball)), points
  `core/current` at it, writes `~/.config/systemd/user/deckhand-core.service` (0644, atomically)
  and runs `systemctl --user daemon-reload`. The unit runs `core/current`'s binary (`Type=exec`)
  with `Restart=on-failure` (not after exit 2 or 3: usage, another core running; at most 5 starts
  a minute), `KillMode=process`
  and `DECKHAND_GUI_LAUNCH=1` (the login shell's environment, as under launchd). It is never
  enabled: `connect` from `core/current` starts it with `systemctl --user start` when no core
  answers, and the idle exit (10 min, exit 0; [Processes](#processes)) stops it. Any other binary, no unit, no user
  manager (or a failed start), another data dir, test mode, Use previous core, or a running
  core's handover: that binary is spawned directly, as before. A handover (an update) of the
  unit's own core to core/current's binary is the exception: the successor takes the old core's
  process (`execve` at the very end of its stop, the holder's secret on a pipe for stdin, as for a
  direct spawn: `core_handover_exec`), so the unit stays active with the same main pid and
  `systemctl --user status|restart|stop deckhand-core` name the core that serves (#135); a
  failed `execve` falls back to a new process in a scope, and so does a unit that is no longer
  `active` (a `systemctl stop` or `restart` during the handover). The new image reaps the
  children it inherited (the holder systemd-run started: `core_reap_inherited`), and a zombie
  holder never counts as alive (`pid_running`). Its log:
  `journalctl --user -u deckhand-core`. `KillMode=process` keeps systemd from killing
  processes left in the unit's cgroup on a stop or restart.
  **Known limits (not fixed; tracked in [#146](https://github.com/McFalljb/deckhand/issues/146)):** a `systemctl --user stop deckhand-core` that lands while a
  handover (an update) is under way stops the old core, but its successor has already been made
  a new process in a `deckhand-core-<rand>.scope` (the unit was no longer `active`, so no exec in
  place) and keeps serving; `status` says inactive until that scope is stopped
  (`systemctl --user stop 'deckhand-core-*.scope'`, a clean stop that keeps the sessions). A
  `systemctl --user restart` landing mid-update ends the same way: the successor serves from a
  scope, and the unit's own new start exits 3 (another core runs). No session is lost either way.
  Not fixed because the core cannot tell a stop from a restart (both are `deactivating`), and the
  holder's supervisor relaunches a successor that never comes, through the unit; telling them
  apart needs systemd's job type and a real-host test.
- **The session holder** (M6-L3, `src/holder/sys_linux.odin`): `keep_sessions` works as on macOS.
  The core starts the holder with `systemd-run --user --scope --collect --unit
  deckhand-holder-<rand> -- deckhand-core hold …`, so it runs in a transient scope of its own and
  stopping or restarting `deckhand-core.service` never reaches the sessions. A core started
  directly (a handover's successor, no unit) gets its own `deckhand-core-<rand>` scope the same
  way (a core that is not the unit's main process: one a 0.4.x handover left in a scope keeps
  handing over into scopes until it stops, by its idle exit or
  `systemctl --user stop deckhand-core-<rand>.scope`, a clean stop that keeps the sessions; the
  next `connect` starts the unit). No user manager, or a scope that does not run the binary within 3 s: spawned directly, with
  a warning in the log. Test mode spawns directly unless `DECKHAND_HOLDER_SYSTEMD=1`. Find them
  with `systemctl --user list-units 'deckhand-*'`. The holder's supervisor relaunches a crashed
  core with `deckhand-core-serve launch` (the unit, else a scope).
  What differs from macOS: a `pidfd` per orphan in an `epoll` set (an upgrade's keeper sees an
  orphan exit, but not its code); the upgrade's handoff reads its peer from `SCM_CREDENTIALS`
  (`SO_PASSCRED`) and, with no pidversion, trusts the pid on a socket only the exec'd image
  holds; a keeper that adopts calls `listen()` again so `SO_PEERCRED` names it; the code check
  is a file check (`trust.code_identity_of_file`: a regular ELF file of ours that other users
  can't write); no TCC disclaim; and no relaunch helper (the macOS app updater's).
- **Linger:** without it the user manager, and the core, stop when the user's last login ends.
  `install` says so; `deckhand-core-serve linger` prints `on`, `off` or `unknown`
  (`loginctl show-user UID`), and `linger --enable` (the user's yes) runs `loginctl
  --no-ask-password enable-linger`. polkit allows it or refuses; then the user runs `loginctl
  enable-linger` themselves. Never sudo. The core reports it in the hello's `machine.linger`.

- **What differs** (`when ODIN_OS` blocks and `*_linux.odin` files): `/proc` in place of libproc
  (a tab's cwd, a process's parent and children; `src/core/proc_linux.odin`); `SO_PEERCRED` in place
  of `LOCAL_PEERTOKEN`, and trust is the same user only, as there is no code signing
  (`src/trust/peer_linux.odin`, [design §8.3](plans/background-core.md#83-trust-in-both-directions));
  no Obj-C shim, so no banners of its own and no App Nap, and the XDG Trash
  (`src/core/trash_xdg.odin`, `src/coremain/platform_linux.odin`); no updater and no quarantine; a core runs as a systemd
  user unit, else directly in its own session (`src/core/launch_linux.odin`).
- **Dirs:** data in `~/.local/share/deckhand`, sockets in `~/.local/state/deckhand/run` (0700;
  never `$XDG_RUNTIME_DIR`, which logout removes). A data dir given with `DECKHAND_DATA_DIR` keeps
  its sockets in `<data>/run`.
- **Checks:** `./build.sh test` type-checks `src/coremain`, `src/holder` and the core's packages
  with `-target:linux_amd64` (about a second). CI's `linux` job builds the core and the holder,
  runs the wires', the trust rules', the holder's (re-exec under load included) and the core's
  unit tests on Linux, `tests/linux-core-smoke.py` (also with `--default-dirs`),
  `tests/linux-holder-smoke.py` (a shell outlives SIGTERM and kill -9 of the core, adopted
  exactly, then from the tails), and `tests/linux-systemd-check.sh --real`, which turns linger
  on for the runner's user (with sudo: CI only) and starts the unit from `connect` (its holder in
  a scope), then restarts and stops it. Last, `linux-holder-smoke.py --systemd` runs a core as a
  transient service with systemd's default `KillMode=control-group` and checks that
  `systemctl --user stop` leaves its shell running.
- **No window on Linux:** the window door refuses every framed hello but a hub's
  (`NO_WINDOW_HERE`): with no code signing, a window hello would be any same-user process's `ui`.

### The browser client

`web/` is the page a core serves for web access ([PROTOCOL.md](PROTOCOL.md) §5b): TypeScript,
Preact and xterm.js, bundled by esbuild, no CDN. It needs Node 22.18 or later.

Branch on the caller for authority; never rewrite a result's content because a browser is attached, except to withhold secrets and tokens the caller can't answer.

```sh
cd web
npm ci             # the pinned packages (package-lock.json)
npm run build      # web/dist/: index.html, app.<hash>.js, app.<hash>.css, icon.<hash>.svg, .gz copies
npm run check      # typecheck, unit tests (node --test), build: what CI's web job runs
```

`./build.sh` runs `scripts/build-web.sh` first, which does `npm ci` (only when the lock file
changed) and `npm run build`. The core embeds `web/dist/` at compile time
(`src/core/web_assets.odin`, `#load_directory`); `web/dist/` is not committed. Without Node the
build goes on and the core embeds a placeholder page (or a stale `web/dist/` already there).
A release build (`DECKHAND_RELEASE=1 ./build.sh`, `scripts/pack-linux.sh`) sets
`DECKHAND_WEB_REQUIRED=1` and fails without it. The page's colours come from the native tokens:
`web/tools/theme.mjs` writes `web/src/theme.gen.css` and `theme.gen.ts` (committed) from
`src/theme.odin` and `src/core/term_palette.odin`; run `npm run build` after changing a look.

## Rebuilding libghostty-vt

```sh
# needs Zig 0.17.0 in toolchain/ (gitignored), checksum from ziglang.org/download/index.json
scripts/build-ghostty.sh                # all targets
scripts/build-ghostty.sh aarch64-macos  # one target
```

The script builds static libraries for macOS arm64 and x86_64, Linux x86_64 and aarch64 (gnu) and
Windows x86_64 (gnu), then repacks each one: it strips debug info (12–22 MB down to about 3 MB),
cuts member names to basenames, and makes Zig's bundled compiler_rt weak so it links next to the
Odin runtime. It uses LLVM's objcopy and ar, found next to `clang`. COFF symbols can't be weakened,
so the Windows library keeps strong compiler_rt symbols; Windows linking is untested.

## Pinned versions

| Dependency | Version |
|---|---|
| Ghostty (libghostty-vt) | `v1.4.0`, commit `83fb95624b0439ee660c2679b43b38c8b63769cd` (`vendor/libghostty-vt/VERSION`) |
| Zig (to build libghostty-vt only) | 0.17.0 (Ghostty 1.4.0 needs exactly 0.17.x) |
| sokol-odin | `cdef8e58162cd657c453e65cb087b9cb5888adb9` (2026-10-29) |
| Clay | `e6cc36941ab2af5d81107617039d6f527a1c660b` (2026-05-20) |
| Odin | dev-2026-09 |
| CEF | `vendor/cef/VERSION` |
| Browser client (`web/`): esbuild, TypeScript, Preact, xterm.js | `web/package.json`, locked in `web/package-lock.json`; Node 22.18+ |
| tree-sitter + 13 grammars | lib `v0.27.1`; grammars at pinned tags in `vendor/tree-sitter/` (`VERSIONS`; refresh with `scripts/vendor-tree-sitter.sh`) |

libghostty-vt's C ABI is not stable yet, and `src/ghostty/ghostty.odin` is hand-written for
v1.4.0. `./build.sh test` checks struct sizes, offsets and key-enum values against the C headers.

**Bumping libghostty-vt** also means checking terminal snapshots (`src/core/snapshot.odin`;
[design §5.5](plans/background-core.md#55-terminal-streams-option-a)):

1. `./build.sh test` must pass `snapshot_stored_corpus`, which decodes the GHOSTSNP snapshots the
   previous library wrote (`tests/vt-corpus/ghostsnp-1/`) and compares each with a live terminal
   fed the same bytes.
2. If the snapshot format version changed (bytes 8–9 of the body after `GHOSTSNP`), add
   `ghostsnp/N` to `SNAPSHOT_FORMATS` ahead of the old one. Keep the old one while a released core
   may still send it.
3. Rerun the full corpus (`tools/vt-snapshot-spike` on the `spike/vt-snapshot` branch) and check
   that `TERM_CONTINUATION_MAX` still covers the parser's longest kept sequence (`osc.zig`
   `MAX_ALLOCATING_BUF`).
4. Add the new version's snapshots under a new directory, keeping the old ones.

## Releases

Releases are built and signed on the release signer's Mac with one command,
`scripts/release.sh --version X.Y.Z`. CI tests every push and builds one release file, the Linux
core's tarball (below), which the Mac then checks and signs.

1. Commit everything, `git tag vX.Y.Z`, `git push origin vX.Y.Z`. The push starts the **Linux
   release tarball** workflow (`.github/workflows/release-linux.yml`, about 90 s). The commit must
   also have a passed run of the **CI** workflow (`ci.yml`): pushes to `main` get one; for a commit
   that is not on `main` (or a docs-only one, which `ci.yml` skips),
   `gh workflow run ci.yml --ref vX.Y.Z`.
2. Optionally, while CI runs: `scripts/release.sh --version X.Y.Z --prepare`. It does the slow
   parts that need no green CI: the release build and the current release's updater (below).
3. `scripts/release.sh --version X.Y.Z` (or first `--no-upload`, a dry run into `dist/` that
   uploads nothing, then `--upload-only` to draft what it left there).
4. Check the draft on GitHub (notes and the six files) and publish it.

What `release.sh` does:

- **Refuses** unless the worktree is clean, HEAD is exactly the tag `vX.Y.Z`, `UPDATE_PUBLIC_KEY`
  is a real key and the key file matches it, and the signing identity is in the keychain.
- **Requires CI's tests**: a successful run of `ci.yml` at exactly the tag's commit, for a push or
  by hand (`workflow_dispatch`). A pull request's run does not count, because it runs only some
  jobs. A run still going, a failed one or none: refused, saying which. `--run-tests` runs
  `./build.sh test` here instead, then the time budgets at their own limits as a warning only.
- **Builds** with `DECKHAND_RELEASE=1 ./build.sh` (CEF, no test hooks: below). The build is reused
  when `build/release-build.stamp` says `build/` already holds one of exactly this commit. It must
  come from a clean tree, with the same flags, signing identity and toolchain (odin, clang, the
  SDK, node), and `build/Deckhand.app` must still have the CDHash recorded then and verify. That is
  how `--prepare` saves the release its build. Every check below runs either way.
  `--fast-codegen` (or `DECKHAND_RELEASE_FAST_CODEGEN=1`) compiles with one LLVM module per file
  instead of per package, which saves about a minute. It **changes the shipped code** (no inlining
  across files within a package), so it is never the default.
- **Checks** with `scripts/check-release-build.sh` that the window, `deckhand-cli`, and Core.app's
  `deckhand-core`, `deckhand-core-serve` and `deckhand` hold the real update key and no test hook.
- **Signs** every `Info.plist`'s version, then the code ([Code signing](#code-signing)), and
  verifies the app and the nested Core.app on its own (`--deep --strict`, identifier
  `dev.deckhand.core`).
- **Packs** the zip, unpacks it again to check its signature and CDHash, and writes the `.sha256`
  and the `.sig` ([Update signing](#update-signing)).
- **Fetches the Linux tarball** (`scripts/release-linux.sh`, [below](#the-linux-tarball)): before
  the build it finds the tag's run of the Linux workflow and refuses if there is none or it
  failed; after the Mac files the run must have passed. It downloads the run's artifact, checks it
  against the sha256 the run printed and checks its listing and binaries, then signs it with the
  update key.
- **Tests the update path:** the current release's updater installs the new zip
  (`tests/scripts/update-from-release.sh`, about 20 s once its build is ready). A published binary
  has no update fixtures, so the script builds the updater from the latest release's tag in a
  temporary worktree (as that tag's update scene does: its window, session holder and background
  core side by side; the core runs the update, so it is built with the test define), offers it the
  new zip from `file://` with that tag's throwaway test key, and checks the installed bundle. That
  build starts in the background before the release build. It is cached in
  `~/Library/Caches/deckhand/update-from-release/<tag>-<odin version>-<fingerprint>/` and checked
  before each use (the tag's commit, each file's sha256); the fingerprint covers odin, clang, the
  SDK and the script. `--prev TAG` names the tag (0.2.0 or later: 0.1.6 and older had no separate
  core and are not supported); `--skip-prev-updater` is only for a first release.
- **Drafts** the GitHub Release with `gh --verify-tag`, only after every check above has passed
  (the Linux tarball is fetched while the zip is made). The tag must be pushed. A re-run replaces a
  draft's files, never a published release's. Then it downloads both `.sig`s again and verifies
  them.

A release, "Deckhand X.Y.Z", carries `deckhand-<version>-macos-arm64.zip` (exactly
`Deckhand.app`), its `.sha256` and its `.sig`, and `deckhand-core-<version>-linux-x86_64.tar.gz`
with its `.sha256` and `.sig`. Until the Developer ID it is self-signed and not
notarized, so Gatekeeper blocks the first open (the README says what to do); the notes say so. The
app is about 340 MB, mostly Chromium, and carries the third-party licences in
`Contents/Resources/licenses/`. The repository's name lives in one place, `UPDATE_REPO` in
`src/core/update_core.odin`; the app's and zip's names come from `UPDATE_APP` and
`ZIP_PREFIX`/`ZIP_SUFFIX` (`src/updatesig/updatesig.odin`).

**After an update, sessions stay.** The new window installs its bundled Core.app to
`<data dir>/core/<version>-<sha12>/`, makes it `current`, and asks the running core to hand over
(`core.handover`): the old core snapshots every terminal at an offset the holder acked, writes
`handover.json`, and starts the new core with the holder's one-time secret. If the holder's
revision changed, the holder then re-execs itself in place. What users see is in
[How Deckhand runs](GUIDE.md#how-deckhand-runs); the design is in
[§7](plans/background-core.md#7-updates-and-version-skew).

**No test hooks in a release** ([design §5.3](plans/background-core.md#53-auth-developer-id-model):
a genuine binary must not be steerable by its environment). Every test and development knob goes
through `hook_env()` in `src/core/test_hooks.odin`, whose `HOOK_ENV` table names them (test mode,
`DECKHAND_DATA_DIR`, `DECKHAND_RUNTIME_DIR`, the pi and Claude stand-ins, the updater's fixtures,
`DECKHAND_SEPARATE_CORE`…). `-define:DECKHAND_TEST_HOOKS=false` compiles the table out, so a release
uses the fixed data and runtime dirs, never enters test mode, and has no `--print-token`.
`scripts/check-env-reads.py` (in `./build.sh test` and `check-release-build.sh`) fails on any
environment read that is not a known literal name, so a new knob can't skip `hook_env()`.
After a release build, run `./build.sh` again before the scenes: they need the hooks.

### The Linux tarball

A Linux machine runs only the core (no window), so its release file is the core, its session
holder, the CLI and the integrations, installed by Deckhand over SSH (M6-E; [design
§8.4](plans/background-core.md#84-install)).

- **Built by CI**, never on the Mac: `.github/workflows/release-linux.yml` on ubuntu-latest, on the
  push of a `v*` tag (also on workflow_dispatch with a `version`, and on pull requests that change
  the packing, as `0.0.0`). It has `permissions: contents: read` and no secrets. It runs
  `scripts/pack-linux.sh X.Y.Z dist`, which builds `deckhand-core-serve` with
  `-define:DECKHAND_TEST_HOOKS=false -define:DECKHAND_VERSION=X.Y.Z`, and the holder and the CLI
  without hooks, checks them with `scripts/check-release-build.sh`, and packs. Then
  `tests/linux-release-check.sh` installs the tarball once. The job uploads the tarball as the
  run's artifact, named after the tarball, and prints `tarball-sha256 <hex> <name>`.
- **The version** is the `DECKHAND_VERSION` define: on Linux `core_version()` returns it, as macOS
  reads Info.plist. So `install` makes `core/X.Y.Z-<sha12>/`, and `check` and the framed hello
  carry the version. The build id (the hello's and `check`'s `build`) is the first 12 of the
  sha256 of the holder and serve pair, as on macOS.
- **Layout** (what M6-E's extractor and `install` expect):
  ```
  deckhand-core-X.Y.Z-linux-x86_64/            the only top-level entry
    deckhand-core-serve   0755  the core; `deckhand-core-serve install --data DIR` installs all below
    deckhand-core         0755  the session holder
    deckhand              0755  the CLI (claude_cli_path on Linux)
    pi/                         the pi integration (extensions/, lib/, skills/, extensions.json, ...)
    claude-code/                the Claude Code plugin (.claude-plugin/plugin.json, bin/, hooks/, skills/)
    LICENSE  THIRD_PARTY_NOTICES.md
  ```
  It is a GNU tar, gzip'd. It holds regular files and folders only: no symlinks, hard links or
  devices (`pack-linux.sh` fails on any). Owner and group are `0:0` (numeric). Modes are
  0755 for folders and executables and 0644 for the rest, nothing writable by group or others.
  Names are sorted, and every mtime is the tag commit's time (`gzip -n`: no name or time in the
  header). `install` on Linux copies `deckhand-core-serve`, `deckhand-core`, `deckhand`, `pi/` and
  `claude-code/` from beside the binary into `core/<key>/`.
- **The `.sig`** is the updater's v3 format with `cdhash none`, since Linux has no code signature.
  The size and the sha256 cover the whole tarball. The manifest signed is exactly:
  ```
  deckhand update v3
  version X.Y.Z
  file deckhand-core-X.Y.Z-linux-x86_64.tar.gz
  size <bytes, decimal>
  sha256 <64 lower-case hex>
  cdhash none
  ```
  Each line ends with `\n`. The `.sig` file is three lines: `deckhand-update-sig v3`,
  `cdhash none`, `signature <base64 Ed25519 over the manifest>`. Use `UPDATE_PUBLIC_KEY`, the key
  the app's updater trusts. In code: `updatesig.linux_tar_name`, `sig_file_parse(text,
  allow_none = true)` (the app's updater never passes it), `updatesig.manifest(..., cdhash =
  "none", format = .V3)` and `updatesig.verify`. `update-sign` signs and verifies it
  (`sign --v3 KEY X.Y.Z TARBALL none SIG`), and refuses `none` for a zip, and a tarball without
  `--v3` or with a CDHash.
- **What release.sh checks before signing** (`scripts/release-linux.sh`, all argv):
  1. The run must be the workflow's, for a `push`, with headBranch `vX.Y.Z` and headSha the tag's
     commit, and it must have passed.
  2. The artifact must be exactly that tarball.
  3. Its sha256 must be the one value the run's log prints.
  4. Every member must be under the top folder, with no `..` part, no absolute path and no link.
     The binaries, `pi/extensions.json` and `claude-code/.claude-plugin/plugin.json` must be
     there.
  5. `check-release-build.sh` must pass on the three binaries.

  It writes `dist/<tarball>.sha256` from the log's value, then signs and verifies.
- **What the Mac's install does** (M6-E, `src/core/machine_install.odin`):
  1. verifies the `.sig` on the Mac (for this Mac's version and the expected name) before
     anything is copied;
  2. checks the tarball's size and sha256 against the signed manifest;
  3. refuses any member that is absolute, has a `..` part, lies outside the one top folder, is
     not a regular file or folder (a symlink, a hard link, a device) or is setuid/setgid;
  4. pipes the tarball over ssh into a new staging folder there, then runs its
     `deckhand-core-serve install --data ~/.local/share/deckhand --allow-hubs`.

  The download's `.sha256` is a convenience only; the `.sig` is the trust anchor.

### Update signing

Deckhand updates itself from GitHub releases (`src/core/update.odin`; for users,
[Updates](GUIDE.md#updates)). The trust anchor is Deckhand's own Ed25519 key, not GitHub or TLS:
an update installs only when its `.sig` verifies under the public key compiled into the app
(`UPDATE_PUBLIC_KEY` in `src/core/update_key.odin`). **The private key lives only on the release
signer's Mac**, never in GitHub, and `release.sh` signs only the bundle it has just built.

- **What is signed** is a short manifest (`src/updatesig/updatesig.odin`):
  `pi-desk update v2\nversion X.Y.Z\nfile deckhand-X.Y.Z-macos-arm64.zip\nsize N\nsha256 HEX\ncdhash HEX\n`
  (v3 after the flip). The CDHash is the main executable's code directory hash, which covers
  `Info.plist` and the resource seal, so every file in the bundle. A signature is bound to one
  version and to the exact app inside: Deckhand checks the CDHash on the unpacked copy, on the
  staged copy, and right before it renames that copy into place. The `.sig` is three lines:
  `pi-desk-update-sig v2`, `cdhash HEX`, `signature BASE64`. Pre-releases are never offered or
  signed.
- **The tool:** `odin build tools/update-sign -out:build/update-sign`, then `keygen FILE`,
  `pubkey KEYFILE`, `sign KEYFILE VERSION ZIP CDHASH SIG`, `verify PUBKEY VERSION ZIP SIG` and
  `manifest VERSION ZIP CDHASH`. It reads the private key only from KEYFILE, never prints it, and
  refuses a KEYFILE that is a link, not yours, not mode `600`/`400`, or in a folder others can
  write. `release.sh` takes it from `--key FILE`, `$DECKHAND_UPDATE_KEY_FILE` or
  `~/.config/deckhand/update.key`.
- **Setting it up** (once): `mkdir -p ~/.config/deckhand && chmod 700 ~/.config/deckhand`,
  `build/update-sign keygen ~/.config/deckhand/update.key`, put the printed public key into
  `UPDATE_PUBLIC_KEY` and commit. Back the key up offline (an encrypted USB stick or a password
  manager), not in iCloud Drive or a repository.
- **Backups of the app.** An update keeps the replaced app as `Deckhand.app.old-<version>` (rolled
  back to if the swap fails) and removes it at the second start after the update.
- **Losing the key** means installed copies can't update automatically: ship a new key in a
  release users install by hand.
- **Rotating it:** ship a release whose `UPDATE_PUBLIC_KEY` is the new key, **signed with the old
  one** (`scripts/release.sh --version X.Y.Z --key OLDFILE --rotating-from OLDPUB`), then sign later
  releases with the new key. If the old key leaked, publish that release quickly and tell users of
  older copies to update by hand.
- **Tests** use a throwaway key, `tests/update/test-key.txt`, public on purpose. It and the update
  fixtures (`DECKHAND_UPDATE_URL`…) are compiled in only with `-define:DECKHAND_UPDATE_TEST=true`.
  `tests/scripts/update.sh` plays the whole flow from `file://` fixtures into a fake install;
  `tests/scripts/release-checks.sh` checks the key-file rules and `release.sh`'s refusals against
  a fake `gh`.

## Contributing

Every user-visible change updates [GUIDE.md](GUIDE.md) in the same branch. `src/docs_test.odin`
(in `./build.sh test`) checks part of this: every action in `src/actions.odin` (label and
shortcut) and every menu item must appear in GUIDE.md, and every command in
`src/core/command_table.odin` that the user or agents may send (`who = .User` or `.Anyone`) must
appear in GUIDE.md or [PROTOCOL.md](PROTOCOL.md). To run only that check (after one `./build.sh`):
`python3 tests/unit.py --only docs_cover_actions_and_commands`.

GUIDE.md is built into the binary and copied to `<data dir>/atlas/GUIDE.md` for Atlas
(`src/core/agent.odin`). If you change Atlas's starter prompt (`ATLAS_PROMPT_STARTER`), add the
previous one to `ATLAS_PROMPT_OLD_STARTERS` so unedited copies are replaced at startup.

Any change to `src/holder`, `src/holderwire` or `src/trust` (tests aside) needs a bump of
`HOLDER_REV` in `src/holder/holder.odin` and `src/core/holder_install.odin`;
`scripts/check-holder-rev.sh` fails CI otherwise ([The session holder](#the-session-holder)).
Before 1.0 the window/core command and state lists may shrink. `api_schema_baseline` still
flags removals and incompatible changes. For a deliberate re-cut, run
`python3 tests/unit.py --only api_schema_baseline -j 2` and review the reported differences
against `schema/released-v1.json`. If every difference is intended, run
`cp build/api-schema-v1.json schema/released-v1.json`, review the diff and rerun the test.
The session-holder handshake is separate and frozen: never re-cut `schema/released-holder.json`
for a window/core change.

## Architecture

Deckhand is written in **Odin** with **Clay** for layout, **sokol** for the window and the GPU,
**libghostty-vt** for terminal emulation and **CEF** for browser tabs. The app targets macOS; the
core and the session holder also build for Linux, as another machine's headless core
([Building the Linux core](#building-the-linux-core)). The platform pieces (the PTY, fonts,
launchd and systemd, signatures and peer checks) sit behind small files so Windows can follow. The design of the process split is
[docs/plans/background-core.md](plans/background-core.md); this section is how it is built.

### Processes

```
Deckhand.app            the window: drawing, input, CEF, app tabs, editor buffers,
  (src/*.odin)          a ghostty-vt copy per shown terminal, a replica of State
      │ core.sock: framed wire (src/corewire), both sides check each other's signature
Deckhand Core.app       the core: State, commands, the control socket, persistence, pi, Claude,
  deckhand-core-serve   jobs, Atlas, updates, a ghostty-vt per terminal
  (src/coremain + src/core)
      ├─ holder.sock: holder wire (src/holderwire)
      │   deckhand-core hold    the session holder: PTYs, every session process as its child,
      │   (src/holder)          output tails and offsets; re-execs itself to upgrade
      └─ --config-fd + core.sock (.Mod tokens)
          deckhand-mod-host     supervised Lua 5.4.7 mod host (tools/deckhand-mod-host): one
                                shared host for display-only mods, dedicated hosts for elevated caps
      └─ --config-fd + pipes, while a browser subscribes to the UI tree (ui.subscribe)
          deckhand-ui-host      the headless Lua UI host (tools/deckhand-ui-host, src/uilua): composes
                                the bundled ui/ package from deck.view projections (core/ui_view.odin);
                                stopped 60 s after the last subscriber (core/ui_supervisor.odin)
```

- **The window** is a client. It dials `core.sock` in the runtime dir; when nothing answers it
  launches a core through launchd (a `gui/<uid>` job whose own process is the core, so it never
  descends from the window and the login's end stops it) and waits up to 15 s. The core streams `state.full`, then `state.delta`s; the window
  decodes them straight into `core.state`, its replica, so the core's read-only helpers work
  unchanged (`core.replica_process`; runtime a window needs but State lacks goes in
  `State.live` and `Tab.live`, `src/core/core_live.odin`). Its commands go to the core and wait
  at most 250 ms for a result. If the connection ends, the window dials again and relaunches a
  core if needed. A failed attempt (the core dropped the new link, sent no state, a hello or peer
  check failed) is retried after a backoff (250 ms, doubling to 4 s; `client_core_tick`); the
  window gives up only when no core answered within a dial's 15 s, the outage passed 15 s, or
  `RECONNECTS_MAX` (6) attempts in a minute were spent. Only a core that said `window.request
  quit` first ends the window at once. The window writes `run/window.log` (`src/window_log.odin`:
  `core.Log_File`, stamped, `redact_secrets`, rotated at 1 MB into `.1`), because the app's stderr
  is `/dev/null`; it raises its soft `RLIMIT_NOFILE` at start (`src/fd_limit.odin`), as the holder
  does. See `src/client_core.odin` and [PROTOCOL.md](PROTOCOL.md) §5a.
- **A core or holder from an ended login** (#202, `src/core/login_session.odin`). A process keeps
  the macOS audit session (the login) it started in, and one that outlives a logout keeps running
  in the dead login: its Mach bootstrap lookups fail (`141: Reentrancy avoided`), so what it
  starts has no account lookups, no system DNS and no Metal compiler. Before its hello the window
  compares the core's session (the audit token it reads on `core.sock`, `val[6]`) with its own
  (`getaudit_addr`). It replaces the core only when it runs in the current GUI login itself (graphic
  access, not remote, and the `gui/<uid>` domain's session) and the core's session is another
  GUI-kind one (its flags by `auditon(A_GETSINFO_ADDR)`): a user has one GUI login at a time, so
  that one has ended. An ssh login's core, or one whose session can't be read, is attached to as
  before. Replacing: SIGTERM (its save), SIGKILL after 20 s, by pid and start time; at most once per
  dial, so a core that won't stop is an error, not a loop. The core applies the same rule to a
  holder at connect: it stops it (its sessions end; its socket goes only once it is gone) and
  starts a new one, and the tabs restore as after Stop All. Both say so in a toast. A launch that
  fails with launchd's 141 from a GUI-kind session never falls back to a direct start (that would
  land in the dead login too), and a core whose launch failed so exits; an ssh caller keeps the
  fallback. Test builds: `DECKHAND_TEST_ASID=N[:ended|:remote]` stands in for the session (scene
  `other-login`).
- **The core** runs headless in a `poll(2)` loop (`src/coremain/serve.odin`). It takes
  `core.lock` (one core per data dir) and `instance.lock` (shared), adopts the holder, restores and
  serves. It runs with or without a window, and exits after 10 idle minutes: no window, no live tab
  process, no job run or enabled scheduled job, and no running tab or job on an online linked
  machine (`core_idle_facts`, `src/core/core_loop.odin`). Job runs are its children, not the holder's.
  Browser and app tabs live in the window; with no window their commands answer `no_window`.
- **The holder** owns the PTYs, so sessions survive the core and the window. It relaunches a core
  that crashes (backoff 1–30 s, giving up after 6 failures in a row). Its own code is in
  [The session holder](#the-session-holder).
- **In-process mode** is the opt-out (Settings › Sessions & chats › *Run sessions in a background
  core* off, or
  `DECKHAND_SEPARATE_CORE=0` in test and development builds): the window runs the core in its own
  process over the in-memory transport (`src/core/window_link.odin`), with the same messages.
- **Quitting** goes through one table, `quit_route` in `src/main.odin`: ⌘Q, the Dock's Quit and
  closing the window close only the window; *Quit Deckhand and Stop All Sessions…* stops the core
  and the holder; logout ends everything: the core and the holder are each a launchd job's own
  process in `gui/<uid>` (`LimitLoadToSessionType` Aqua), so launchd sends them SIGTERM when the
  login ends (the core saves; the holder's sessions end). Before #202 the job ran `__detach`,
  whose forked child belonged to no job and outlived the logout; one still running from then is
  replaced by the next login (above). `__detach` stays for an older core's handover launch.
  User-facing behaviour:
  [How Deckhand runs](GUIDE.md#how-deckhand-runs).
- **On Linux** there is no window and no Core.app: `core/<version>-<sha12>/` holds
  `deckhand-core-serve` and `deckhand-core`, the core runs as the systemd user unit
  `deckhand-core.service` (or in a `deckhand-core-<rand>` scope), and the holder in a
  `deckhand-holder-<rand>` scope of its own ([Building the Linux core](#building-the-linux-core)).
- **Core.app** (`dev.deckhand.core`, `LSUIElement`) holds `MacOS/deckhand-core` (the holder),
  `MacOS/deckhand-core-serve` (the core) and `MacOS/deckhand` (the CLI), and the integrations in
  `Resources/integrations/`. The core and the holder are two binaries because linking both into
  one trips an Odin LLVM assertion at `-o:speed`. The window installs the whole Core.app to
  `<data dir>/core/<version>-<sha12>/` (verified against our DR, then quarantine stripped;
  `current` and `previous` are symlinks), and runs it from there, so an app update never pulls a
  binary from under live sessions (`src/core/core_versions.odin`). *Use previous core* hands over
  to `previous`. Old versions are removed when the next installed core starts, once no open tab
  uses them: the install itself removes nothing (the window or `install` cannot know what the
  core's tabs use). After adopting its tabs, the core (`core_collect_after_adopt`, on a thread:
  `ps` can take seconds; never a test-mode core or one outside `<data dir>/core/`) removes every
  version that is neither `current` nor `previous`, that no process's command line names, and
  that no running pi tab loads its pi integration from. pi sets its process title, so `ps` shows
  just `pi`; each pi tab records its folder instead (`Tab_Reload.origin`, kept in `tokens.json`).
  New pi tabs load it through `core/current` while the core is current's, so those never hold
  a version ([HARNESSES.md](HARNESSES.md) §3). While a pi tab adopted from a core older than that
  record runs, or the session holder did not attach or was lost, nothing is removed. Installs and
  the collection share `<data dir>/core/.install.lock`: an install holds it from before it makes or
  reuses its version's folder until `current` points there; a collection that finds it held skips
  until the next core start. A known gap, older than this and not made wider by it: Antigravity
  and Copilot tabs, and Claude tabs without Deckhand's status line in their `--settings` (the
  status line off, managed settings, their own settings file), name their version only in their
  environment (`DECKHAND_CLI`), which `ps` does not show, so that version can be removed under them
  two updates on; their hooks then do nothing until the tab restarts. `Deckhand.app` keeps `MacOS/deckhand-cli` and `Resources/pi`/`claude-code`,
  because older tabs run them by path.

**What links what.** `src/core` (package `core`) imports no window code: no sokol, Clay, CEF or
Obj-C shims. The holder imports only `holderwire`, `trust` and `jsonguard`; `src/coremain` may
import only `core` and `holder` and has its own Obj-C shim. `scripts/check-core-boundary.sh` (in
`./build.sh test` and CI) enforces this. The window (`src/`, package `main`) names the core's
declarations as `core.X`.

### The session holder

`src/holder`: the holder's wire (`src/holderwire`, frozen bootstrap subset, golden vectors), its
launchd detach (`detach.odin`), the supervisor that relaunches the core (`supervisor.odin`) and
the in-place upgrade (`upgrade.odin`, `keeper.odin`, `state.odin`;
[design §7.3](plans/background-core.md#73-holder-upgrade-re-exec)): same pid, every session kept,
with a keeper process that hands the PTYs only to an image that passes the signature check. The
core's side is `src/core/holder_*.odin`. A core upgrades an older attached holder to the one it
bundles, once per run. In a development build the palette's *Restart session holder* upgrades to
the one you just built (`src/core/holder_restart.odin`; no palette entry in a release). A holder
lost mid-run (a send timed out, a rejoin failed) shows a bar in the window with its own **Restart
session holder** in every build: it attaches again to a holder that still answers, offers to stop
one that does not, and starts a new one when it is gone (`holder_recover`,
`src/core/holder_recover.odin`; users: [How Deckhand
runs](GUIDE.md#how-deckhand-runs)). `DECKHAND_HOLDER_REV=N` (test builds) makes the app take its bundled holder
for rev N. The re-exec tests use `build/deckhand-core-hooks`, built with test hooks.

### Source map

Paths are relative to `src/`. `src/core/<file>_core.odin` holds the types the core needs from a
window file `src/<file>.odin`.

```
main.odin           sokol app: init, frame, event; the quit routes; picks separate or in-process
client.odin, client_core.odin   the window as a client: dial, hello, replica, reconnect, handover at attach
coremain/           deckhand-core-serve: serve (the poll loop), __detach, check, install, launch
holder/             the session holder (above); holderwire/ its wire
corewire/           the window/core framed wire, the socket and in-memory transports (golden vectors in tests/framed-wire/v1/)
trust/              who may talk to whom: own signature, peer DR checks by audit token (Linux: same user, SO_PEERCRED)
updatesig/          the update manifest and its Ed25519 signature
jsonguard/          the check in front of every parse of input Deckhand does not control
core/state.odin     State: the one plain, serialisable app state (ids, no pointers)
state_view.odin     the window's `state: ^core.State` (the replica, or the core's own in process)
core/commands.odin  the Command union and run_command: the only code that changes State
core/command_table.odin  every command: args, who may send it, confirm class, long-running
core/command_schema.odin  command JSON schemas and examples (`list_commands`, `describe`)
core/state_wire.odin, state_read.odin  the state stream and its decoder; the window/core baseline is in schema/
core/window_link.odin  the window's door: commands as `ui`, state.subscribe, window.command
core/window_hooks.odin, window_requests.odin  what the core asks of the window (window.request) and the window's facts
core/tabhost_route.odin, tabhost_link.odin  browser, app, Markdown and editor tabs: records in the core, views in the window
core/core_loop.odin core_tick: inbox, terminals, persistence, jobs, Claude
core/core_live.odin runtime a separate window shows that is not State
core/core_handover.odin, core_versions.odin  handing a core over; installed cores, current and previous
core/holder_*.odin  the core's side of the holder: client, install, adopt, successor, restart, recover
core/launchd_darwin.odin  launching the core or holder outside the app (launchd detach)
core/inbox.odin     command inbox: any thread submits, the main thread drains
core/events.odin    events, the command log, own-event filter
core/socket.odin    control socket: hello and tokens, subscriptions, pi-tab bridge routing
core/ctl.odin       `deckhand --ctl`: a tiny socket client for scripts and tests
core/json_*.odin    JSON (PROTOCOL.md); a command's follows its struct's `cmd` tags (command_codec.odin)
core/term.odin      one terminal, the core's side: PTY (or the holder's), libghostty-vt, size
core/term_stream.odin, term_view_stream.odin  a terminal's bytes streamed to the window's copy
term_view.odin      the window's side of a terminal: drawing, selection, input encoding
core/snapshot.odin  terminal snapshots (GHOSTSNP, the VT fallback) and the screen hash
core/pty*.odin      the PTY: forkpty (macOS, Linux); ConPTY later
core/persist.odin   workspace.json (PERSISTENCE.md)
core/login_env.odin the login shell's environment (Launch environment, below)
core/sessions.odin, titles.odin  pi's sessions and their titles
core/claude*.odin   Claude Code tabs (CLAUDE-TABS.md); ../tools/deckhand-cli/ the CLI its plugin runs
core/codex.odin     Codex tabs: command line, per-run hooks and MCP server, version rule (CODEX.md)
core/usage.odin, usage_codex.odin, usage_claude.odin, usage_pi.odin, ../ui/deckhand/components/usage.lua  quota and usage per account/provider plus the Usage overlay (Parent vs Subagents & By Role breakdown): Codex's app-server, Claude Code's status line & background check, pi/Antigravity local session transcripts, the USAGE section (GUIDE.md "Usage", CODEX.md §6b, CLAUDE-TABS.md §6c)
core/harness*.odin  which coding agents are installed; the checklist's install and update; harness_overlay.odin: user/mod rule overlays with unconditional guards (HARNESSES.md §6a)
core/pi_integration.odin  the bundled pi integration (HARNESSES.md)
core/subagent_frontmatter.odin, core/subagent_profiles.odin, core/subagent_export.odin  unified YAML frontmatter parser/serializer/linter, Codex .toml parser, built-in & custom global/project subagent CRUD, 7 templates, 5-harness discovery/shadowing/reversible adoption, and non-mutating content-addressed 5-harness export
core/panel_action.odin  structured right-sidebar panel rows (context progress bars, cost, indent rails, collapsible workflow/nested trees, inline prompt bar) and local-user panel.action dispatch (pi bridge + Claude/Antigravity transcript open)
core/agent.odin, ../ui/deckhand/components/atlas.lua  Atlas and its page (ATLAS.md)
core/ledger.odin, core/safety_dial.odin  provenance ledger with undo; Safety Dial and mod controls
core/memory_index.odin, core/memory_parsers.odin, core/memory_write.odin  SQLite FTS5 (schema v12) memory/transcript index with per-role subagent telemetry and typed Loaded/Recall memory store
core/skills.odin, core/pending_proposals.odin, core/rejections.odin  shared skills, Inbox customization approvals and remembered dismissals (ATLAS.md §6a)
core/mod_caller.odin, core/mod_host.odin, core/mod_surfaces.odin, core/mod_exec.odin  mod caller/capabilities, supervised mod host lifecycle, mod panels/bars/styles, mods' commands (exec)
core/mod_open.odin  a mod's card: mod.toml's icon and open, the Mods page's details (set_page_detail) and a card's click (mod_open)
core/services.odin, core/services_run.odin  services (P3, docs/plans/mods-and-services.md §4): service.toml's parser and approval hash, the state machine (svc_step, svc_check), and the runner: spawn through the session holder, the claim, the group stop and cleanup, health, logs, services.json, the service_* commands
ui_mod_prompt.odin  interactive mod prompts (a protected host overlay over the Lua tree)
lua_sandbox/        vendored sandboxed Lua 5.4.7 engine (vendor/lua/; used by `deckhand do` and mod host)
../tools/deckhand-mod-host/  supervised Lua mod host child process
lua_sandbox/ui_vm.odin, uilua/  the Lua UI runtime: the UI VM profile (pure select/render), the component host (slots, replace/wrap, ui.state, inspect), resilient loading (uilua.host_load: a broken user or mod file left out), safe mode, the package reader
core/ui_view.odin, core/ui_supervisor.odin  deck.view projections (redacted), the headless UI host's supervisor
../tools/deckhand-ui-host/  the headless Lua UI host child process
ui_host_bridge.odin  the window's UI: its own uilua.Host over the window's deck.view (bundled ui/, the user's <data>/ui files, approved mods' ui/), the tree laid out by ui_tree.odin, input routed by provider trust; Edit UI's native actions and the conflict pins (<data>/ui/winners.json)
../ui/              the bundled Lua UI package (api.lua, deckhand/root.lua, components, themes)
../examples/mods/   dogfood Lua mods (blocked-permission-bell, finished-sessions-panel, worktree-session, git-fetch-all)
core/jobs*.odin, ../ui/deckhand/components/jobs.lua  jobs
core/update*.odin  Deckhand's own updates
core/agent_status.odin  each terminal tab's status (OSC 7501, the bridge), unread, roll-ups
core/notify.odin, ../ui/deckhand/components/notifications.lua  the bell
core/sidebar.odin, ../ui/deckhand/components/sidebar.lua  the left column (the Projects tree and the Attention view)
core/needing_you.odin  what needs you, in order, on every machine: next needing you, the Attention view, the fleet pill, the Dock badge
core/mark_read.odin  mark all read
../ui/deckhand/components/fleet.lua  the fleet overlay
closed_tabs.odin    Reopen closed tab (the window's memory only)
core/machines.odin  other machines over SSH: the registry, the link, statuses (PROTOCOL.md §5a)
core/machine_mirror.odin, machine_route.odin  their sessions, jobs and bells here; commands run there
core/machine_install.odin, machine_page.odin  install and update a machine's core; a machine's web page in a local tab
core/window_sock.odin  the window's and the hub's door on core.sock (sshd check, Allow other machines)
core/web*.odin      web access (PROTOCOL.md §5b): the HTTP listener and WebSocket, pairing, the embedded client, the browser's views (the sidebar, the Deck, its push notifications)
coremain/web_cli.odin  `deckhand-core-serve web …`
coremain/svc_run.odin  `deckhand-core-serve svc-run`: a service's program as the holder runs it (log on stdout/stderr, the run lock and a kept PTY slave fd inherited, then execv)
../web/             the browser client (TypeScript; The browser client, above; includes web/src/app/AtlasPage.tsx, Bars.tsx)
core/handoff.odin, ../ui/deckhand/components/handoff.lua  new session on another machine
core/pi_handoff.odin  Continue this conversation on <machine>: pi only, this Mac outward (#115)
coremain/connect.odin  `deckhand-core-serve connect`: the far end of a machine's ssh link
core/systemd_unit.odin, launch_linux.odin, proc_linux.odin  the Linux core: its systemd unit, launching, /proc
core/lock_holder.odin  who holds a lock file when a second core is refused
core/files.odin, fs_model.odin  the core's file operations (Settings' file rows)
core/changes.odin, diff_view.odin  changes and their diff tabs
core/settings_files.odin  Settings' files and rows: agents' settings files by an allowlist
core/settings_registry.odin  every setting: its section, card, label, action and command
../ui/deckhand/components/settings.lua  Settings (⌘,): sections, search, cards
../ui/deckhand/components/mods.lua, mod_detail.lua  the Mods page: every mod as a card, and one mod's details
syntax/             shared Tree-sitter queries, tokens and document symbols (build/ts.a).
                    Borrowed UTF-8 snapshots or piece-table reads + incremental edits: native
                    keeps zero-copy parsing, and a headless core needs no attached window.
                    Imports neither core nor window; the Document Service owns access and revisions.
editor*.odin, core/editor*_core.odin  editor tabs
markdown*.odin      the Markdown parser and preview
browser*.odin, core/browser*.odin  browser tabs (BROWSER.md); app_tab.odin, frames.odin app tabs (ENGINE-BRIDGE.md)
core/panes*.odin, pane_geometry.odin  split panes (placed by the Lua tree)
pane_chrome.odin    the bars inside a surface: browser, terminal find, editor toolbar, breadcrumbs and outline, the app-tab bar
actions.odin        user-facing actions (label, shortcut, command): the palette, buttons, menus
menubar.odin, ui.odin  the menu bar; the Clay lifecycle, primitives and the host's protected overlays
ui_tree.odin, ui_overlay.odin  the Lua tree laid out natively; the protected overlays' placement
../ui/deckhand/root.lua  the window's whole UI: the navigator, the work column, Atlas, the overlays (palette, New Session, fleet, usage, notifications, Edit UI)
theme.odin, font.odin, text_*.odin, icons.odin, logos.odin  looks, text, icons
native/             Obj-C and C shims: platform, CEF, frames, editor (FSEvents without WatchRoot: editor_watch.odin stats each root; Trash)
platform*.odin, win_os.odin  what the window asks of the OS
ghostty/            Odin bindings for libghostty-vt
autotest.odin       DECKHAND_SCRIPT test mode
*_test.odin         unit tests (TESTING.md)
```

### The programmable UI

Since W14 every screen in the window and in a browser is composed in Lua: there are no Odin screen
builders or Preact screens left. The design is
[programmable-ide/W01-ARCHITECTURE.md](programmable-ide/W01-ARCHITECTURE.md); the API mods and
users write against is [UI-API.md](UI-API.md). One package of components renders one semantic tree;
the window lays it out natively and a browser draws the same tree.

```
ui/ (api.lua, deckhand/root.lua, components/*.lua, themes/*.lua)   the bundled package
  + <data dir>/ui/ (the user's overrides and components) + approved mods' ui/
      │ composed by src/uilua over src/lua_sandbox/ui_vm.odin (select/render pure, intents only act)
      ▼ a uiir.Tree (src/uiir): nodes, keys, actions; ui.full / ui.patch on the wire
  window: ui_host_bridge.odin  ── ui_tree.odin lays it out in Clay ── surface_registry.odin
  browser: core/ui_supervisor.odin ── deckhand-ui-host ── ui.full/ui.patch ── web/src/uitree/
```

| Where | What |
|---|---|
| `ui/` | the bundled Lua package: `api.lua` (the `ui.*` constructors), `deckhand/root.lua` (the shell: navigator, work column, Inspector, Atlas, the overlays), `deckhand/components/` (The Bridge, the session list, Sessions · IDE · Jobs · Tools, the Inspector with Crew, Atlas's Control Center with Ship's Log, Settings, Dry Dock, Edit UI, …) and `deckhand/themes/` (Study 06, Graphite, Warm, Ghostty; each dark and light) |
| `src/uiir/` | the shared UI IR: the node tree (`ir.odin`), `uiir_check` (`validate.odin`), `diff`/`apply` (`diff.odin`) and the `ui.full`/`ui.patch` codec (`codec.odin`). Pure: the core links it (`scripts/check-core-boundary.sh`) |
| `src/lua_sandbox/ui_vm.odin` | the UI profile of the Lua sandbox: a persistent VM whose modules register in `.Load`, whose `select` and `render` are pure (side effects raise) and whose intents may act; `render`'s node table is walked straight into a `uiir.Tree_Builder` |
| `src/uilua/` | the component host: slots, `extend`/`replace`/`wrap`, `ui.state`, selector invalidation, transactional reload with rollback and safe mode (`reload.odin`), resilient loading (`host_load`: a broken user or mod file left out with its file and line), the package reader (`package_load.odin`), themes (`theme.odin`), inspection for Edit UI (`inspect.odin`) and the headless line protocol (`headless.odin`) |
| `src/ui_host_bridge.odin` | the window's own `uilua.Host` over `deck.view` projections of its replica (`core/ui_view.odin`); routes activations by provider trust (bundled, user, mod); Edit UI's native actions and the conflict pins (`<data dir>/ui/winners.json`) |
| `src/ui_tree.odin` | the native walker: a `uiir.Tree` laid out as Clay elements keyed by node id; the hand's state (a field's draft, caret, IME, scroll, split ratios, focus) stays here; protected natives (approval, origin label, attention, recovery) are drawn by the host only |
| `src/surface_registry.odin` | the Surface & Layer Registry: per frame, where each surface (terminal, editor, browser, app, Markdown, diff) draws, which layer paints what, what a point hits and the focus order; `surface_registry_check` runs its invariants every frame in test builds |
| `src/core/ui_view.odin`, `src/core/ui_supervisor.odin` | the `deck.view` projections (redacted, per client) and the supervisor of the headless host |
| `tools/deckhand-ui-host/` | the headless UI host: the core's child while a browser subscribes to the UI tree, stopped 60 s after the last one; JSON lines in (`view.full`/`view.delta`, `ui.subscribe`/`ui.event`/`ui.ack`), one `ui.full`/`ui.patch` per client profile (`desktop`, `compact`) out. It never reads a source from disk: the core sends the bytes |
| `web/src/uitree/` | the browser's renderer of the same tree: `Host.tsx` (the page once paired), `Renderer.tsx` and `tokens.ts` (the same semantics as `ui_tree.odin`), `store.ts` (`ui.full`/`ui.patch` applied, acks), `Surfaces.tsx` and `WebEditor.tsx` (terminals and core-owned documents), `PhoneInspector.tsx` (Phone Study 03's pull-up Inspector) |

The window builds `build/deckhand-ui-host` beside the mod host (`build.sh`'s `build_ui_host`; the
bundle ships it in `Deckhand Core.app/Contents/MacOS/`, the Linux tarball beside
`deckhand-mod-host`). How each part is tested: [TESTING.md](TESTING.md#the-programmable-ui).

### Data flow per terminal

```
child (pi, claude, codex, shell) <-> PTY master, owned by the holder (or the core when Keep sessions is off)
  output: holder reads, keeps a 1 MiB tail -> holder.sock -> core's ghostty-vt
          -> term stream (snapshot, then bytes) -> the window's ghostty-vt for a shown tab -> draw
  replies to queries (DA, DSR, colours): only the core's terminal answers
  input:  window's key/mouse/paste encoders -> term stream -> core -> PTY
```

A shown tab is parsed twice, a hidden one once. The window's copy falls behind only by
snapshots: past a credit limit the core sends a fresh snapshot instead of bytes.

### Commands and state

Clicks, shortcuts, test scripts and the control socket all build a `Command` that names its
target by id and submit it to the core's inbox. The core's main thread drains it each tick, runs
`run_command` (which returns `Result{ok, error, created_id, pending, confirmation}`), bumps
`state.version` only if State changed, and emits an event. Events go to `<data dir>/commands.log`,
redacted and rotated at 10 MB. The window's commands arrive over its link as caller `ui`.

Closing a busy tab or stopping running sessions asks in a bar in the window. By default only the
user confirms, but the user can let a caller confirm with its own token (`trusted`) or skip
confirmation (`auto`) per command class.

Runtime resources such as PTYs and terminals live outside `State`, in `terms`, keyed by tab id.
Raw keystrokes for the focused terminal go straight to its stream; agents use `send_text`. State
and command code never calls sokol; what it needs from the window goes as `window.request`.

### The control socket

The core listens on `core.sock` in a per-user `0700` runtime dir and gives each pi tab
`DECKHAND_SOCKET` and its own `DECKHAND_TOKEN` (caller `panel`); Claude and Codex tabs get
tokens of their own, accepted only from the tab's processes ([CLAUDE-TABS.md](CLAUDE-TABS.md),
[CODEX.md](CODEX.md)). The bridge of Deckhand's pi
integration ([HARNESSES.md](HARNESSES.md)) reports `pi.session` and `pi.status`, publishes panels
with `panel.set` and receives `pi.prompt`, `pi.reload` and `pi.wait_idle`. Atlas drives the app
through the same socket with the integration's `desk` tools (PROTOCOL.md §8). The window uses the
same socket with a framed hello.

For local scripts, `build/deckhand --print-token script DIR` prints one
`export DECKHAND_SOCKET=… DECKHAND_TOKEN=…` line, then `build/deckhand --ctl '{"type":"get_state"}'`
talks to the running core (PROTOCOL.md §9). With a separate core, `--ctl` launches one if none
answers. Release builds have no `--print-token`; there **Copy a control token** (Settings › Deckhand, or
the palette) puts the same line on the clipboard.

### Sessions and tabs

A session's cwd comes from the header line of its pi session file, because pi's directory names
are lossy. Its title follows `pi --resume`: the latest `session_info` name, else the first user
message with text, then a `/goal` objective, else "Untitled session · <created>". Each file is
read once, then only what pi appended (`titles.odin`). Opening a session runs
`pi --session <file>` in its cwd; a new one runs `pi --session-id <uuid>` with a UUID Deckhand
picks. Both go through `$SHELL -l -c`.

`Tab_Kind` is a union (`Pi_Tab`, `Shell_Tab`, `Editor_Tab`, `Markdown_Tab`, browser and app tabs…).
Each open session has its agent's tab at index 0 plus any others. Sessions you switch away from
keep running. A Markdown tab is a read-only editor plus a preview laid out by `markdown_view.odin`
from Deckhand's own parser. See [BROWSER.md](BROWSER.md) and [TAB-PROTOCOL.md](TAB-PROTOCOL.md).

### Terminals

The child gets `TERM=xterm-256color`, `COLORTERM=truecolor` and `TERM_PROGRAM=Deckhand`, and the
identity variables of whatever terminal launched Deckhand are removed.

Printable keys travel as text from the CHAR event, right for any keyboard layout. Ctrl, Alt and
special keys are encoded from KEY_DOWN. Option acts as Alt, so Option+letter sends ESC+letter. The
macOS line-editing keys are Ghostty's defaults (`mac_key_text` in `term_view.odin`): ⌘⌫ sends
Ctrl-U, ⌘← Ctrl-A, ⌘→ Ctrl-E, ⌥← ESC b, ⌥→ ESC f; ⌥⌦ (ESC d) is Deckhand's own. ⌘K stays the
palette.

When the program tracks the mouse (pi does), clicks, drags and the wheel go to it, and Shift+drag
selects instead. Otherwise a drag selects and scrolls past the edges; double-click selects a word,
triple-click a line, Shift+click extends, ⌘C copies.

## Looks

`set_theme {"name": "graphite" | "warm" | "ghostty" | "study06"}` switches the look live, and
`set_reduce_motion {"on": true}` turns off fades and the running pulse. Every size, colour and
timing the chrome uses is a token in `src/theme.odin`, so `ui.odin` has no raw numbers or colours.
A look also sets the terminals' default colours through libghostty-vt, so pi's TUI blends with the
chrome; `ghostty` is Ghostty 1.4.0's defaults. Motion redraws only while something moves.

Each look has a dark and a light variant. `set_appearance {"mode": "system" | "light" | "dark"}`
picks one; `system` follows macOS live through KVO on `NSApp.effectiveAppearance`.

When the terminals' default colours change, a program that enabled mode 2031 gets
`CSI ? 997 ; 1|2 n`, and `CSI ? 996 n` is answered. pi enables 2031 when its theme follows the
terminal (`pi --use-theme system`, say) and then queries the colours again. Light terminals derive
the 256-colour cube and grey ramp from the look's colours (Ghostty's `palette-generate`).

## Test mode and scenes

What tests exist and when to run them: [TESTING.md](TESTING.md). This section is how test mode
itself works.

> **Paid scenes start your real pi** with your own credentials (`bridge-e2e.sh`, `home-e2e.sh`,
> `text-pi.sh`, `LOOKS_PI=real looks.sh`). Every other scene uses a fake HOME and a fake pi, never
> touches your data and needs no network.

Scenes run `build/deckhand` as it is; `./build.sh scenes` builds it first when needed. Like the
app, scenes run with a separate core by default; `DECKHAND_SEPARATE_CORE=0` or `1` overrides the
saved setting for one run (test and development builds only).

### How test mode works

`DECKHAND_SCRIPT=file build/deckhand DIR` plays a script of synthetic events through the normal
event handler; the script commands are listed at the top of `src/autotest.odin`. Scripts submit
commands (`command {"type":"close_tab","tab_id":$tab}`) and check results with
`assert_state PATH VALUE` and `assert_result PATH VALUE`. The app exits with status 1 if an assert
failed. While a script runs, real keyboard and mouse input is ignored. With a separate core, every
state read first waits until the core ran what the window sent, and a script line's core half
(`jobs_clock`, `detach_window`) goes to the core as `script.core`.

Test mode is quiet, so scenes can run while someone uses the Mac: the app never activates, and its
window sits behind the desktop picture and ignores the mouse. It still draws, so frames, CPU
numbers and screenshots work. A script's copies and pastes use a pasteboard of its own.
`DECKHAND_QUIET=0` shows the window so you can watch a run.

`shot NAME` raises the window without taking focus and captures it into `build/shots/NAME.png`.
Test mode logs to `build/test-data/`, and saves and restores the workspace only when
`DECKHAND_DATA_DIR` is set. It draws at a fixed backing scale, `DECKHAND_SCALE` (1 to 4, default
1), so a scene's pixels are the same on every Mac.

**Test mode never starts a real `pi` or `claude` unless told to.** Every launch path runs a
stand-in or refuses, and prints the refusal on stderr:

- **pi tabs** run `DECKHAND_CMD` (it gets pi's arguments as `"$@"`); without it they exit 127,
  unless `DECKHAND_REAL_PI=1` opts in (the paid scenes).
- **Claude tabs** run `DECKHAND_CLAUDE_CMD`; without it they exit 127. No opt-in.
- **Codex tabs** run `DECKHAND_CODEX_CMD`; without it they exit 127. No opt-in.
- **Jobs** run only the `pi_path` setting (a scene's fake), or pi from PATH with
  `DECKHAND_REAL_PI=1`.
- **Installs and updates** from the coding agents checklist run `DECKHAND_INSTALL_CMD`
  (`tests/scripts/fake-install.sh`); without it they exit 127. No opt-in.

**Which harnesses a scene has** (`src/core/harness.odin`): in test mode Deckhand looks for pi and
Claude Code only under the scene's fake HOME, never on PATH, so your own installs never change a
scene. pi counts as installed when `DECKHAND_CMD` is set or a stand-in is in `~/.pi/agent/bin`;
Claude Code when `claude-stub.sh` put one in `~/.local/bin`.

Other knobs: `DECKHAND_LOG_COMMANDS=1` prints every event. `deckhand --fresh` starts without
restoring the saved workspace and keeps the old file as `workspace.json.bak-<time>`.

### Test mode as an interface for external apps

Programs that run in app tabs ([ENGINE-BRIDGE.md](ENGINE-BRIDGE.md)) can test themselves end to end
in Deckhand's test mode, as the fake app does in `app-tab.sh`. For them these variables are a
**stable interface**: any change to one is noted in the release notes and here.

| Variable | Meaning |
|---|---|
| `DECKHAND_SCRIPT` | the script to play; turns test mode on |
| `DECKHAND_CMD` | replaces pi with this shell command (pi's arguments as `"$@"`) |
| `DECKHAND_DATA_DIR` | the data dir (workspace, app logs `apps/<tab_id>.log`, screenshots `apps/shots/`) |
| `DECKHAND_RUNTIME_DIR` | where the control socket lives (PROTOCOL.md §1); a fresh one per run keeps runs apart |
| `DECKHAND_SCALE` | the backing scale, 1 to 4, default 1 |
| `DECKHAND_QUIET` | `0` shows the window |

What an app's test can rely on:
- `command {...}` runs a command now. A long-running one (`app_call`, `app_screenshot`) is waited
  for, and its result is never missed. A script waits at most 120 s, or the command's own
  `timeout_ms` + 10 s, then fails with `TIMEOUT`.
- The app's hello reply is the first line Deckhand sends it (PROTOCOL.md §2).
- The exit status is 1 if an assert failed; the log has `ASSERT FAILED` or `TIMEOUT` lines and
  ends with `done: N asserts, M failed`.

`tests/scripts/app-calls.sh [ROUNDS] [CALLS]` checks these promises under load.

### Launch environment

`src/core/login_env.odin` runs at startup, before any thread.

**GUI launches import the login shell's environment.** A GUI launch is one whose parent is launchd
(Dock, Finder, Spotlight, `open`) or whose `PATH` is launchd's bare one; `DECKHAND_GUI_LAUNCH=1` or
`0` forces it, and test mode is never one without `DECKHAND_GUI_LAUNCH=1`. It runs
`$SHELL -i -l -c` (own session, stdin `/dev/null`, killed after 4 s), reads `env -0` and merges
(`login_env_compose`): the shell's values win, inherited variables it didn't print stay,
`PWD`/`OLDPWD`/`SHLVL`/`_`/`DECKHAND_*` never come from it, and `PATH` is the shell's order plus
inherited folders it lacks. With no answer: `PATH` plus the fallback folders that exist
(`DECKHAND_PATH_DIRS` in tests). A shell that exits without printing the markers (an rc file that
execs another shell, as `exec zsh` in `~/.bashrc`, loses the `-c`; #135) is asked again as
`$SHELL -l -c` (the login profile only, the same 4 s; never after a timeout), and the log says
which answered or that neither did. Values are never printed or logged.

**Claude Code's session markers never pass through** (`claude_session_marker`: `CLAUDECODE`,
`CLAUDE_CODE_CHILD_SESSION`, `CLAUDE_CODE_ENTRYPOINT`, `CLAUDE_PID`, `CLAUDE_CODE_SESSION_*` and
the rest a running claude sets in its children). They leave the process environment at every
launch and `child_base_env` drops them again; otherwise a Deckhand opened from a Claude session
would start its Claude tabs as that session's children. A launch from inside a Claude session also
asks the login shell, and the parent's other Claude settings (`CLAUDE_CONFIG_DIR`,
`CLAUDE_EFFORT`…) are left out unless the shell sets them itself. `ANTHROPIC_*` always stay.
`DECKHAND_GUI_LAUNCH=0` keeps everything but the markers. A core launch also drops what Deckhand
sets for tabs (tokens, socket, tab ids: `core_launch_env`).

**Refresh shell environment** (`refresh_shell_env`) asks again on a worker and keeps the result for
new tabs, apps and jobs' default PATH; nothing calls `setenv` after startup. `PI_TAB_CMD` and
`CLAUDE_TAB_CMD` fall back to pi's managed install (`$PI_CODING_AGENT_DIR/bin`, `~/.pi/agent/bin`)
and Claude's (`~/.local/bin`, `~/.claude/local`), absolute folders only.

Deckhand's own sh scripts run as `$SHELL -l -c SCRIPT` for a POSIX login shell, and as
`/bin/sh -c SCRIPT` in the imported environment for a known non-POSIX one (fish, nushell, xonsh,
elvish, ysh, tcsh/csh, pwsh: `shell_is_posix`). Shell tabs still open `$SHELL -l`.

**Whether a harness is installed** (`harness_installed`, the same for pi, Claude Code and Codex): a
stat of the new tabs' PATH and the harness's own install folders, else the login shell's
`command -v <name>` (on a worker, at most 10 s, the harness never run). Until the shell answers,
it counts as there; only a clean "no" says it is missing, so one that only `.zprofile` adds is not
reported missing after a timeout. `PI_CODING_AGENT_DIR` is read as pi
reads it; a custom `sessionDir` is not followed.

Unit tests: `src/core/login_env_test.odin` (fake shells, never yours).

### The scenes

`tests/scripts/run.sh SCRIPT` runs one script against a fake HOME and a fake pi; the other scenes
have their own shell scripts in `tests/scripts/`, each with a header saying what it checks.
[TESTING.md](TESTING.md#scenes) lists them by tier; `tests/scenes.txt` is the list the runner reads.

The window's layout invariants (`surface_registry_check`, `src/surface_registry.odin`) hold on every
frame the Lua tree lays out: the live window checks them each frame in test builds, and the tree's
proofs (`src/ui_proof_test.odin`, `src/ui_tree_test.odin`, in `./build.sh test`) fail on any frame
that breaks them.

To see the project tree your own session store would give, without running the app (paths only,
from the newest session header of each folder):

```sh
python3 -I scripts/tree-dryrun.py > /tmp/store.tsv
DECKHAND_TREE_DRYRUN=/tmp/store.tsv odin test src -define:ODIN_TEST_THREADS=1 -define:ODIN_TEST_NAMES=main.tree_dryrun
```

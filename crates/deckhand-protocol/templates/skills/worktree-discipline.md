---
needs: shell
name: worktree-discipline
description: Rules and commands for isolating every change in its own git worktree, never touching the user's main checkout, uncommitted edits or stashes. Use whenever you or a worker will change code in a git repository.
---

# Worktree discipline

## Rules
- Each change gets its own worktree on its own branch. One writer per worktree.
- Never edit, reset, checkout, clean or stash in the user's main checkout. Their uncommitted
  edits are theirs.
- Never `git stash pop`, `drop` or `clear`. Never `git reset --hard`, `git clean -f` or
  `git checkout -- .` outside a worktree you created.
- Commit locally in the worktree. Pushing, opening PRs and merging need the user's go-ahead.

## Create
```bash
git -C <repo> status --short            # look, don't touch
git -C <repo> fetch origin
git -C <repo> worktree add -b <type>/<slug> <parent>/<repo>-worktrees/<slug> origin/main
```
Put every worktree at `<parent>/<repo>-worktrees/<slug>` (outside the main checkout — never nested inside `<repo>` and never loose flat siblings like `<repo>-wt-<slug>`) so tools that scan the repo do not pick them up. Hand the path to a worker as `folder`.

## Inspect
```bash
git worktree list
git -C <wt> log --oneline origin/main..
git -C <wt> diff --stat origin/main..
```

## Clean up (only your own, after merge or abandonment, with the user's OK)
```bash
stop=$(git -C <wt> status --short; git -C <wt> submodule foreach --quiet --recursive 'git status --short
  git branch -r --contains HEAD | grep -q . || echo "UNPUSHED $sm_path"
  git log --branches --not --remotes --format="LOCAL-ONLY $sm_path %h %s"')
[ -z "$stop" ] || printf 'NOT CLEAN, ask the user:\n%s\n' "$stop" >&2  # must print nothing
git -C <wt> status --short --ignored                       # look: removing deletes ignored files too
git -C <wt> submodule foreach --quiet --recursive 'git status --short --ignored | sed "s|^|$sm_path: |"' # look, the same
out=$(git -C <repo> worktree remove <wt> 2>&1) || { if [ -z "$stop" ] && printf '%s\n' "$out" | grep -q 'working trees containing submodules'; then git -C <repo> worktree remove --force <wt>; else printf '%s\n' "$out" >&2; false; fi; }
# git refuses any worktree with initialised submodules ("working trees containing submodules cannot
# be moved or removed") before it looks for changes, so its "contains modified or untracked files"
# refusal never comes there: --force runs only for that error and only when $stop is empty; any
# other error is printed
git -C <repo> branch -d <branch>                           # -d, not -D
```
- If the `stop` check prints anything: ask, never force. It sees the worktree, each submodule's
  changes, its HEAD and its local branches; commits only in a submodule's stash or reflog are not
  checked, so if you made any there, ask.
- For the two `git status --ignored` lists, build output and caches (`build/`, `node_modules/`, `dist/`,
  `.cache/`) are fine to lose; anything else (`.env`, keys, notes, data) means ask first.
- If `git worktree remove` fails with any error other than the submodule one: report the printed error
  and ask.
- If a guardrail asks for approval on the `--force` line: ask the user.
- If `branch -d` refuses: `-D` on your own branch is fine only when its PR was merged with the same
  commit the branch has now (the usual squash-merge case):
  ```bash
  gh pr view <branch> --json state,headRefOid -q '.state + " " + .headRefOid'  # MERGED <sha>
  git -C <repo> rev-parse <branch>                                             # the same <sha>
  ```
  Otherwise (not MERGED, a different sha: commits added after the merge, or an older PR with the
  same branch name) report that it is unmerged and ask.

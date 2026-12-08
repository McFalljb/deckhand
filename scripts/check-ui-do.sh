#!/bin/sh
# Static guard for window Odin files (`src/*.odin`, excluding `*_test.odin`):
# Flags fire-and-forget `ui_do(core.<Mutating_Cmd>...)` calls for mutating user commands whose
# failures must surface via `ui_do_checked(...)`, `ui_do_menu(...)`, `ui_run(...)`, or
# `client_async_start(...)`.
#
# Lines with an explicit `// ui-do-ok: <reason>` annotation are allowed.
#
#   scripts/check-ui-do.sh [ROOT]
set -eu
ROOT=${1:-$(cd "$(dirname "$0")/.." && pwd)}
cd "$ROOT"

files=""
count=0
for f in src/*.odin; do
  [ -f "$f" ] || continue
  case "$f" in
    *_test.odin) continue ;;
  esac
  files="$files $f"
  count=$((count + 1))
done

if [ "$count" -eq 0 ]; then
  echo "check-ui-do: ok (0 files)"
  exit 0
fi

# shellcheck disable=SC2086
out=$(awk '
  function strip_comment(line,    i, n, ch, nxt, in_dq, in_bq, esc, res) {
    n = length(line)
    in_dq = 0; in_bq = 0; esc = 0; res = ""
    for (i = 1; i <= n; i++) {
      ch = substr(line, i, 1)
      if (in_dq) {
        res = res ch
        if (esc) { esc = 0 }
        else if (ch == "\\") { esc = 1 }
        else if (ch == "\"") { in_dq = 0 }
      } else if (in_bq) {
        res = res ch
        if (ch == "`") { in_bq = 0 }
      } else {
        nxt = (i < n) ? substr(line, i + 1, 1) : ""
        if (ch == "/" && nxt == "/") break
        if (ch == "\"") in_dq = 1
        else if (ch == "`") in_bq = 1
        res = res ch
      }
    }
    return res
  }

  BEGIN {
    mutating = "^(Job_Run_Now|Job_Stop|Jobs_Pause|Jobs_Resume|Set_Job_Limits|Job_Save|Job_Delete|Job_Open|Job_Mark_Read|" \
               "Add_Project|Rename_Project|Set_Pinned|" \
               "Add_Claude_Account|Rename_Claude_Account|Remove_Claude_Account|Set_Claude_Account_Default|" \
               "Add_Antigravity_Account|Rename_Antigravity_Account|Remove_Antigravity_Account|Set_Antigravity_Account_Default|" \
               "Reveal_In_Finder|Fs_Reveal_Path|Set_Claude_Default_Flags|Set_Folder|Set_Home_Dir|Set_Pi_Extension|Rescan|" \
               "Memory_Rebuild|Set_Atlas_Learns|Set_Mods_Enabled|Set_Prompt_Recall|Set_Memory_Cross_Project|" \
               "Set_Mod_Allow_Hide_Rows|Set_Safety_Dial|Set_Learning_Paused|Set_Mods_Paused|Set_Review_Model|Mod_Reload|" \
               "Changes_Stage|Changes_Unstage|Changes_Discard|Changes_Commit|Changes_Stage_Hunk|" \
               "Comment_Edit|Comment_Delete|Comment_Resolve|Comments_Clear|Comments_Send_Now|" \
               "Save_File|Reload_File|Refresh_Usage|Update_Download|Update_Install|" \
               "Machine_Add|Machine_Remove|Machine_Rename|Set_Web_Access|Set_Machines_Reachable|" \
               "Delete_Path|Create_File|Create_Dir|Rename_Path|Fs_Copy|Worktree_Cleanup|Claude_Rename)$"
  }

  FNR == 1 {
    pending_ui_do = 0
    pending_line = 0
    pending_raw = ""
  }

  {
    raw = $0
    has_ok = (raw ~ /\/\/[[:space:]]*ui-do-ok:/)
    code = strip_comment(raw)
    trimmed = code
    gsub(/^[[:space:]]+|[[:space:]]+$/, "", trimmed)

    if (pending_ui_do) {
      if (has_ok) {
        pending_ui_do = 0
      } else if (trimmed != "") {
        if (match(trimmed, /^core\.([A-Za-z0-9_]+)/)) {
          seg = substr(trimmed, RSTART + 5, RLENGTH - 5)
          if (seg ~ mutating) {
            print FILENAME ":" pending_line ": unchecked ui_do(core." seg "…): " pending_raw " " trimmed
          }
        }
        pending_ui_do = 0
      }
    }

    if (raw ~ /^[[:space:]]*\/\//) next
    if (has_ok) next

    s = code
    while (match(s, /(^|[^A-Za-z0-9_])ui_do[[:space:]]*\([[:space:]]*core\.([A-Za-z0-9_]+)/)) {
      seg = substr(s, RSTART, RLENGTH)
      sub(/.*core\./, "", seg)
      if (seg ~ mutating) {
        print FILENAME ":" FNR ": unchecked ui_do(core." seg "…): " raw
      }
      s = substr(s, RSTART + RLENGTH)
    }

    if (code ~ /(^|[^A-Za-z0-9_])ui_do[[:space:]]*\([[:space:]]*$/) {
      pending_ui_do = 1
      pending_line = FNR
      pending_raw = raw
    }
  }
' $files)

if [ -n "$out" ]; then
  printf '%s\n' "$out" | while IFS= read -r l; do echo "check-ui-do: $l"; done
  echo "check-ui-do: FAILED: use ui_do_checked(), ui_do_menu(), ui_run(), or client_async_start() for mutating commands"
  exit 1
fi
echo "check-ui-do: ok ($count window files)"

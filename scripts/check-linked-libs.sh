#!/bin/sh
# Fail if anything in an app would load a library that is neither in the app nor part of macOS. Such
# an app opens only on the Mac that built it (0.32.0 and 0.32.1 wanted /nix/store/…/libiconv.2.dylib:
# issue 716). Reads each Mach-O file's load commands and rpaths with otool -l.
# On Linux it reads ELF files with readelf: the program's loader, the libraries and the rpaths. What a
# Linux program may want is glibc and gcc's own library, by name.
# Usage: scripts/check-linked-libs.sh APP   (or any folder with programs)
#   Allowed: /usr/lib/ and /System/Library/ (part of macOS, on every Mac); @rpath/, @loader_path/ and
#   @executable_path/, when the file is in APP. Anything else, or an rpath out of the app, is named.
# Exit 1 then, or if APP holds no program; 2 for wrong use.
set -eu
[ $# = 1 ] && [ -d "$1" ] || { echo "usage: $0 APP" >&2; exit 2; }
APP=$(cd "$1" && pwd -P)
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
find "$APP" -type f \( -perm -u+x -o -name '*.dylib' -o -name '*.so' -o -name '*.node' \) -print > "$TMP/files"
status=0 n=0
bad() { echo "check-linked-libs: ${f#"$APP"/} $*" >&2; status=1; }
while IFS= read -r f; do
  if [ "$(uname -s)" = Linux ]; then
    LC_ALL=C readelf -h "$f" > /dev/null 2>&1 || continue
    n=$((n + 1))
    LC_ALL=C readelf -lW "$f" | sed -n 's/.*program interpreter: \(.*\)\]$/\1/p' > "$TMP/out"
    while read -r path; do
      case "$path" in /lib64/ld-linux-x86-64.so.2 | /lib/ld-linux-aarch64.so.1) ;; *) bad "is started by $path" ;; esac
    done < "$TMP/out"
    LC_ALL=C readelf -dW "$f" | sed -n 's/.*(\([A-Z]*\)).*: \[\(.*\)\]$/\1 \2/p' > "$TMP/links"
    while read -r kind path; do
      case "$kind $path" in
        SONAME\ * | R*PATH\ '$ORIGIN') ;; # (beside the program)
        R*PATH\ *) bad "looks for libraries in $path" ;;
        NEEDED\ lib[cm].so.6 | NEEDED\ libdl.so.2 | NEEDED\ libpthread.so.0 | NEEDED\ librt.so.1 | \
          NEEDED\ libgcc_s.so.1 | NEEDED\ ld-linux-x86-64.so.2 | NEEDED\ ld-linux-aarch64.so.1) ;;
        *) bad "loads $path" ;;
      esac
    done < "$TMP/links"
    continue
  fi
  case "$(file -b "$f")" in *Mach-O*) ;; *) continue ;; esac
  n=$((n + 1))
  # (otool reads "a(b)" as member b of archive a: name such files by a symlink, as check-minos.sh)
  ln -sf "$f" "$TMP/obj"
  otool -l -arch all "$TMP/obj" > "$TMP/out" || { bad "cannot be read by otool"; continue; }
  # every LC_LOAD_DYLIB (weak, lazy, re-exported and upward ones too) and LC_RPATH; LC_ID_DYLIB is a
  # library's own name
  awk '$1 == "cmd" { cmd = $2 }
    (cmd ~ /DYLIB$/ && cmd != "LC_ID_DYLIB" && $1 == "name") || (cmd == "LC_RPATH" && $1 == "path") {
      kind = $1; sub(/^ *(name|path) /, ""); sub(/ \(offset [0-9]+\)$/, ""); print kind, $0 }' "$TMP/out" | sort -u > "$TMP/links"
  while read -r kind path; do
    case "$path" in
      /*/../*) bad "loads $path" ;;
      /usr/lib/* | /System/Library/*) ;;
      @rpath/* | @loader_path/* | @executable_path/*)
        [ "$kind" = path ] || [ -n "$(find "$APP" -path "*/$(basename "$path")" -type f -print -quit)" ] ||
          bad "loads $path, which is not in the app" ;;
      @loader_path | @executable_path) ;;
      *) if [ "$kind" = path ]; then bad "looks for libraries in $path"; else bad "loads $path"; fi ;;
    esac
  done < "$TMP/links"
done < "$TMP/files"
[ $n -gt 0 ] || { echo "check-linked-libs: no program in $1" >&2; exit 1; }
[ $status = 0 ] || { echo "check-linked-libs: $1 would not open on another machine: link what the system has, or put it in the app" >&2; exit 1; }
echo "check-linked-libs: $n programs and libraries load only what is in the app or part of the system"

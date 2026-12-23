#!/bin/sh
# scripts/check-linked-libs.sh on small apps: what is in the app or part of macOS passes, anything
# else fails and is named. Usage: sh tests/check-linked-libs-test.sh   (needs clang, on Linux cc)
set -eu
cd "$(dirname "$0")/.."
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
fail=0
printf 'int f(void){return 0;}\n' > "$T/lib.c"
printf 'int f(void); int main(void){return f();}\n' > "$T/main.c"
app() { # NAME LIBRARY-NAME [LINKER-FLAG]...: an app whose program loads the library by that name
  a="$T/$1.app"; lib=$2; shift 2
  mkdir -p "$a/Contents/MacOS" "$a/Contents/Frameworks"
  clang -dynamiclib -install_name "$lib" "$T/lib.c" -o "$T/libf.dylib"
  clang "$T/main.c" "$T/libf.dylib" "$@" -o "$a/Contents/MacOS/Some App"
}
want() { # NAME pass|WORDS
  if scripts/check-linked-libs.sh "$T/$1.app" > "$T/out" 2>&1; then got=pass; else got=$(cat "$T/out"); fi
  case "$got" in *"$2"*) echo "ok: $1" ;; *) echo "FAIL: $1: want \"$2\", got: $got"; fail=1 ;; esac
}
if [ "$(uname -s)" = Linux ]; then # (cc has to be the system's: nix's makes programs for nix only)
  elf() { # NAME LIBRARY-NAME [LINKER-FLAG]...
    a="$T/$1.app"; lib=$2; shift 2
    mkdir -p "$a"
    cc -shared -fPIC -Wl,-soname,"$lib" "$T/lib.c" -o "$T/libf.so"
    cc "$T/main.c" "$T/libf.so" "$@" -o "$a/some program"
  }
  elf system libdl.so.2; want system pass
  elf nix /nix/store/0abc-libf-1/lib/libf.so; want nix "some program loads /nix/store/0abc-libf-1/lib/libf.so"
  elf other libf.so.1; want other "loads libf.so.1"
  elf rpath libdl.so.2 -Wl,-rpath,/nix/store/0abc-libf-1/lib; want rpath "looks for libraries in /nix/store/0abc-libf-1/lib"
  elf loader libdl.so.2 -Wl,--dynamic-linker=/nix/store/0abc-glibc-2/lib/ld-linux-x86-64.so.2
  want loader "is started by /nix/store/0abc-glibc-2/lib/ld-linux-x86-64.so.2"
  mkdir "$T/empty.app"; want empty "no program in"
  [ $fail = 0 ] && echo "check-linked-libs ok"
  exit $fail
fi
app system /usr/lib/libf.dylib; want system pass
app nix /nix/store/0abc-libf-1/lib/libf.dylib; want nix "Contents/MacOS/Some App loads /nix/store/0abc-libf-1/lib/libf.dylib"
app brew /opt/homebrew/lib/libf.dylib; want brew "loads /opt/homebrew/lib/libf.dylib"
app local /usr/local/lib/libf.dylib; want local "loads /usr/local/lib/libf.dylib"
app bare libf.dylib; want bare "loads libf.dylib"
app climbs /usr/lib/../local/lib/libf.dylib; want climbs "loads /usr/lib/../local/lib/libf.dylib"
app missing @rpath/libf.dylib -Wl,-rpath,@executable_path/../Frameworks; want missing "loads @rpath/libf.dylib, which is not in the app"
cp "$T/libf.dylib" "$T/missing.app/Contents/Frameworks/"; want missing pass
app rpath @rpath/libf.dylib -Wl,-rpath,/nix/store/0abc-libf-1/lib; cp "$T/libf.dylib" "$T/rpath.app/Contents/Frameworks/"
want rpath "looks for libraries in /nix/store/0abc-libf-1/lib"
# a library that is only wanted if it is there, and one inside another library
clang -dynamiclib -install_name /nix/store/0abc-libf-1/lib/libf.dylib "$T/lib.c" -o "$T/libf.dylib"
app weak /usr/lib/libf.dylib; clang "$T/main.c" -Wl,-weak_library,"$T/libf.dylib" -o "$T/weak.app/Contents/MacOS/Some App"
clang -dynamiclib -install_name /nix/store/0abc-libf-1/lib/libf.dylib "$T/lib.c" -o "$T/libf.dylib"
clang "$T/main.c" -Wl,-weak_library,"$T/libf.dylib" -o "$T/weak.app/Contents/MacOS/Some App"; want weak "loads /nix/store"
app inner @rpath/libg.dylib -Wl,-rpath,@executable_path/../Frameworks
clang -dynamiclib -install_name /nix/store/0abc-libf-1/lib/libf.dylib "$T/lib.c" -o "$T/libf.dylib"
clang -dynamiclib -install_name @rpath/libg.dylib -Wl,-reexport_library,"$T/libf.dylib" -o "$T/inner.app/Contents/Frameworks/libg.dylib"
want inner "Contents/Frameworks/libg.dylib loads /nix/store"
mkdir "$T/empty.app"; want empty "no program in"
# the build and the release run it, the release on the app it unpacks from the zip people download
grep -q '^  scripts/check-linked-libs.sh build/Deckhand.app$' build.sh || { echo "FAIL: build.sh does not check the app it built"; fail=1; }
grep -qF 'scripts/check-linked-libs.sh "$TMP/check/$APP_NAME"' scripts/release.sh || { echo "FAIL: release.sh does not check the app in the zip"; fail=1; }
[ $fail = 0 ] && echo "check-linked-libs ok"
exit $fail

//! How every program of Deckhand's is linked on macOS: all of them use this crate, and the search path goes
//! with it.

fn main() {
    println!("cargo::rerun-if-changed=../../window/link");
    // The `libc` crate asks for `-liconv`. Under nix (devbox) the linker would take the one in /nix/store,
    // which no other Mac has, and the program would not start there. `window/link/libiconv.tbd` names macOS's
    // own, and is found first. scripts/check-linked-libs.sh checks what was built.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        println!("cargo::rustc-link-search=native={}/../../window/link", env!("CARGO_MANIFEST_DIR"));
    }
}

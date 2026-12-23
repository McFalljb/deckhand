//! How the app is linked on macOS.

fn main() {
    println!("cargo::rerun-if-changed=link");
    // The `libc` crate asks for `-liconv`. Under nix (devbox) the linker would take the one in
    // /nix/store, which no other Mac has, and the app would not open there. `link/libiconv.tbd` names
    // macOS's own, and is found first. scripts/check-linked-libs.sh checks what was built.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        println!("cargo::rustc-link-search=native={}/link", env!("CARGO_MANIFEST_DIR"));
    }
}

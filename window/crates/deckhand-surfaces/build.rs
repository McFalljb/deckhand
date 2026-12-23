//! Compiles src/native/frames_macos.m (the frame channel the Odin window and the fake app also
//! link) as it is, with build.sh's flags. `native/wake.h` goes in front of it.

use std::path::Path;

const MACOS_MIN: &str = "14.0"; // build.sh's MACOS_MIN

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let source = Path::new("../../../src/native/frames_macos.m");
    let wake = Path::new("native/wake.h");
    println!("cargo::rerun-if-changed={}", source.display());
    println!("cargo::rerun-if-changed={}", wake.display());

    // wake.h hooks the one thing the file stores atomically, its wake flag
    let text = std::fs::read_to_string(source).expect("src/native/frames_macos.m");
    let stores = text.matches("atomic_store(").count();
    assert!(stores > 0 && stores == text.matches("atomic_store(&g_wake, 1)").count(), "frames_macos.m stores something else atomically: native/wake.h would wake for it");

    cc::Build::new().file(source).flag("-fobjc-arc").flag(format!("-mmacosx-version-min={MACOS_MIN}")).flag("-include").flag(wake).extra_warnings(false).opt_level(2).compile("dh_frames");
    for framework in ["Metal", "IOSurface", "CoreVideo", "CoreFoundation", "Foundation"] {
        println!("cargo::rustc-link-lib=framework={framework}");
    }
    println!("cargo::rustc-link-lib=bsm");
}

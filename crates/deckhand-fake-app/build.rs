//! Compiles what the pictures need on macOS, each from the one place it has: the connect half of the frame channel, which an
//! engine can copy as it is, and the drawing.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let sources = ["../../src/native/frames_macos.m", "../../tests/fake-app/render_macos.m"];
    // (build.sh's flags, and its oldest macOS)
    cc::Build::new().files(sources).flag("-fobjc-arc").flag("-mmacosx-version-min=14.0").extra_warnings(false).opt_level(2).compile("fake_app_frames");
    for source in sources {
        println!("cargo::rerun-if-changed={source}");
    }
    for framework in ["Metal", "IOSurface", "CoreVideo", "CoreFoundation", "Foundation"] {
        println!("cargo::rustc-link-lib=framework={framework}");
    }
    println!("cargo::rustc-link-lib=bsm");
}

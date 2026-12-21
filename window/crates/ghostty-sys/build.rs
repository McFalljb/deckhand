//! Links the prebuilt libghostty-vt for the target (vendor/libghostty-vt/<triple>/lib): the same
//! archives the Odin app links (src/ghostty/ghostty.odin). They are self-contained (no libc++).

use std::env;
use std::path::PathBuf;

fn main() {
    let var = |name: &str| env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let (os, arch) = (var("CARGO_CFG_TARGET_OS"), var("CARGO_CFG_TARGET_ARCH"));
    let (dir, file) = match (os.as_str(), arch.as_str()) {
        ("macos", "aarch64") => ("aarch64-macos", "libghostty-vt.a"),
        ("macos", "x86_64") => ("x86_64-macos", "libghostty-vt.a"),
        ("linux", "aarch64") => ("aarch64-linux-gnu", "libghostty-vt.a"),
        ("linux", "x86_64") => ("x86_64-linux-gnu", "libghostty-vt.a"),
        ("windows", "x86_64") => ("x86_64-windows-gnu", "ghostty-vt-static.lib"),
        _ => panic!("no prebuilt libghostty-vt for {arch}-{os} (vendor/libghostty-vt)"),
    };
    let vendor = PathBuf::from(var("CARGO_MANIFEST_DIR")).join("../../../vendor/libghostty-vt");
    let lib = vendor.join(dir).join("lib");
    assert!(lib.join(file).is_file(), "missing {}", lib.join(file).display());
    println!("cargo:rustc-link-search=native={}", lib.display());
    match os.as_str() {
        "windows" => {
            // verbatim: whichever name the toolchain expects (x.lib, libx.a), the file is this one
            println!("cargo:rustc-link-lib=static:+verbatim={file}");
            for sys in ["ntdll", "kernel32", "advapi32"] {
                println!("cargo:rustc-link-lib=dylib={sys}");
            }
        }
        _ => {
            println!("cargo:rustc-link-lib=static=ghostty-vt");
            if os == "linux" {
                println!("cargo:rustc-link-lib=dylib=m");
            }
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", lib.join(file).display());
}

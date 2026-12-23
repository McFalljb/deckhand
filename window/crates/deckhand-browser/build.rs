//! Compiles the CEF shim (src/native/cef_macos.m, as it is) with build.sh's flags and sets
//! `cfg(dh_cef)`, if everything it needs is there: the `cef` feature, macOS on arm64, no
//! DECKHAND_NO_CEF=1, and the pinned CEF (vendor/cef/VERSION) unpacked by scripts/fetch-cef.sh.
//! Otherwise the crate is its stub. Nothing is ever downloaded here.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const MACOS_MIN: &str = "14.0"; // build.sh's MACOS_MIN
const CEF_API_VERSION: &str = "15600"; // build.sh's CEF_API_VERSION
const NATIVE: &str = "../../../src/native";
const PIN: &str = "../../../vendor/cef/VERSION";

fn main() {
    println!("cargo::rustc-check-cfg=cfg(dh_cef)");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={PIN}");
    for name in ["DECKHAND_NO_CEF", "DECKHAND_CEF_CACHE"] {
        println!("cargo::rerun-if-env-changed={name}");
    }
    let set = |name: &str| env::var_os(name).is_some();
    let target = |name: &str| env::var(name).unwrap_or_default();
    if !set("CARGO_FEATURE_CEF") || env::var("DECKHAND_NO_CEF").is_ok_and(|v| v == "1") {
        return;
    }
    if target("CARGO_CFG_TARGET_OS") != "macos" || target("CARGO_CFG_TARGET_ARCH") != "aarch64" {
        return;
    }
    let cef = match find() {
        Ok(cef) => cef,
        Err(why) => {
            println!("cargo::warning=browser tabs are built without CEF: {why} (scripts/fetch-cef.sh gets it)");
            return;
        }
    };
    let native = Path::new(NATIVE);
    for file in ["cef_macos.m", "cef_polish.inc", "cef_polish_pure.h", "cef_popup_slots.h"] {
        println!("cargo::rerun-if-changed={}", native.join(file).display());
    }
    let mut shim = cc::Build::new();
    shim.file(native.join("cef_macos.m")).include(native).include(&cef).define("CEF_API_VERSION", CEF_API_VERSION);
    shim.flag("-fobjc-arc").flag(format!("-mmacosx-version-min={MACOS_MIN}")).extra_warnings(false).opt_level(2);
    if !set("CARGO_FEATURE_TEST_HOOKS") {
        shim.define("DH_RELEASE", "1");
    }
    shim.compile("dh_cef");
    for framework in ["Metal", "IOSurface", "Cocoa"] {
        println!("cargo::rustc-link-lib=framework={framework}");
    }
    println!("cargo::rustc-cfg=dh_cef");
}

fn pin(text: &str, key: &str) -> String {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).unwrap_or_default().to_string()
}

/// The unpacked CEF: one beside its pin, else fetch-cef.sh's cache, trusted by that script's own
/// rule (its stamp, and the archive it came from still has the pinned checksum).
fn find() -> Result<PathBuf, String> {
    let beside = Path::new(PIN).with_file_name("");
    if beside.join("include/capi/cef_app_capi.h").exists() {
        return Ok(beside);
    }
    let text = std::fs::read_to_string(PIN).map_err(|e| format!("{PIN}: {e}"))?;
    let (version, file, sha) = (pin(&text, "CEF_VERSION"), pin(&text, "CEF_FILE_macosarm64"), pin(&text, "CEF_SHA256_macosarm64"));
    if version.is_empty() || file.is_empty() || sha.is_empty() {
        return Err(format!("{PIN} has no pin for macosarm64"));
    }
    let cache = match env::var_os("DECKHAND_CEF_CACHE") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env::var_os("HOME").ok_or("no HOME")?).join("Library/Caches/deckhand/cef"),
    };
    let tree = cache.join(version).join("macosarm64");
    let archive = cache.join("downloads").join(file);
    println!("cargo::rerun-if-changed={}", tree.join(".ok").display());
    if !tree.join(".ok").exists() || !archive.exists() {
        return Err("it is not in the cache".into());
    }
    let sum = Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(&archive).output().map_err(|e| format!("shasum: {e}"))?;
    if String::from_utf8_lossy(&sum.stdout).split_whitespace().next() != Some(&sha) {
        return Err("the cached archive has not the pinned checksum".into());
    }
    Ok(tree)
}

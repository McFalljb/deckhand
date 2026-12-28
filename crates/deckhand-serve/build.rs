use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-env-changed=DECKHAND_VERSION");
    println!("cargo:rerun-if-env-changed=DECKHAND_WEB_REQUIRED");
    // web/build.mjs writes a flat directory. Never follow an entry out of that directory, even at build time.
    let root = Path::new("../../web/dist");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    if root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        for entry in fs::read_dir(root).unwrap() {
            let entry = entry.unwrap();
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
            if entry.file_type().unwrap().is_file() && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
                files.push(name);
            }
        }
    }
    assert!(env::var("DECKHAND_WEB_REQUIRED").as_deref() != Ok("1") || files.iter().any(|name| name == "index.html"), "build web/dist before building the core");
    files.sort();
    let mut table = String::from("&[\n");
    for name in files {
        table.push_str(&format!("({name:?}, include_bytes!({:?}) as &[u8]),\n", root.join(name.as_str()).canonicalize().unwrap()));
    }
    table.push(']');
    fs::write(Path::new(&env::var_os("OUT_DIR").unwrap()).join("web.rs"), table).unwrap();
}

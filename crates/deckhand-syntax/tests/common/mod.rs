use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

use deckhand_syntax::{Code, Language, Limits, Refused, Syntax};

pub static SYNTAX: LazyLock<Syntax> = LazyLock::new(Syntax::new);

/// Reads with room and time for everything.
pub fn read(language: Language, text: &str) -> Result<Code, Refused> {
    let limits = Limits { bytes: 1 << 24, symbols: 2000, cancelled: &AtomicBool::new(false), out_of_time: &|| false };
    let code = SYNTAX.read(language, text, &limits)?;
    code.check(text, &limits).unwrap();
    Ok(code)
}

/// Every text in tests/v1, by name.
pub fn samples() -> Vec<(String, String)> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/v1");
    let names = folder.read_dir().unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut samples: Vec<_> = names.filter_map(|name| Some((name.strip_suffix(".sample")?.to_owned(), std::fs::read_to_string(folder.join(&name)).unwrap()))).collect();
    samples.sort();
    samples
}

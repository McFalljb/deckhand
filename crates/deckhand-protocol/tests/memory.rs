//! What it takes to refuse a message: memory within `READ_FACTOR_MAX`, and a refusal that fits a frame.
//! One test, since the counter is of the whole program.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use deckhand_protocol::{
    error::ErrorCode,
    limits::{CLIENT_BYTES_MAX, READ_FACTOR_MAX},
    message::{BadMessage, read_client, write},
};

struct Counting;
static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: it only counts; `System` does the work, with the arguments as they came.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        MOST.fetch_max(NOW.fetch_add(layout.size(), Relaxed) + layout.size(), Relaxed);
        // SAFETY: as it was asked for.
        unsafe { System.alloc(layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // (a large one is moved by its pages, and isn't there twice)
        MOST.fetch_max(NOW.fetch_add(size, Relaxed) + size - layout.size(), Relaxed);
        NOW.fetch_sub(layout.size(), Relaxed);
        // SAFETY: `at` came from here, with this layout.
        unsafe { System.realloc(at, layout, size) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Relaxed);
        // SAFETY: `at` came from `alloc` above, with this layout.
        unsafe { System.dealloc(at, layout) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;

/// The refusal, and the most memory that was in use on the way to it.
fn refused(message: &str) -> (BadMessage, usize) {
    let before = NOW.load(Relaxed);
    MOST.store(before, Relaxed);
    let bad = read_client(message.as_bytes()).expect_err("it is refused");
    (bad, MOST.load(Relaxed) - before)
}

#[test]
fn a_large_bad_message_is_refused_with_little() {
    const ID: &str = "req_0000000000000003_0000000000000001_1";
    let command = |fields: &str| format!(r#"{{"type":"command","id":"{ID}","command":{{"type":"{fields}}}}}"#);
    // (what is taken grows with the message, so most needn't be large)
    for (size, all) in [(1 << 20, true), (8 << 20, false), (CLIENT_BYTES_MAX as usize - 200, false)] {
        let of = |piece: &str| piece.repeat(size / piece.len());
        let list = |piece: &str| format!("[{}0]", of(piece));
        let cases = [
            ("a list of numbers", ErrorCode::BadMessage, format!(r#"{{"type":"ping","n":{}}}"#, list("0,"))),
            ("a list of lists", ErrorCode::BadMessage, format!(r#"{{"type":"ping","n":{}}}"#, list("[[]],"))),
            ("a text for a number", ErrorCode::BadMessage, format!(r#"{{"type":"ping","n":"{}"}}"#, of("x"))),
            ("one that is longer when it is shown", ErrorCode::BadMessage, format!(r#"{{"type":"ping","n":"{}"}}"#, of("\u{7f}"))),
            ("one for an object", ErrorCode::BadMessage, format!(r#"{{"type":"panes","panes":["{}"]}}"#, of("\u{7f}"))),
            ("no end", ErrorCode::BadMessage, format!(r#"{{"type":"ping","n":"{}"#, of("\\n"))),
            ("a kind of message", ErrorCode::BadMessage, format!(r#"{{"type":"{}"}}"#, of("\u{7f}"))),
            ("a key", ErrorCode::BadMessage, format!(r#"{{"type":"ping","{}":1}}"#, of("\\t"))),
            ("a key twice", ErrorCode::BadMessage, format!(r#"{{"type":"ping","{0}":1,"{0}":1}}"#, &of("\u{7f}")[..size / 6 * 3])),
            ("a command", ErrorCode::UnknownCommand, command(&format!(r#"{}""#, of("\u{7f}")))),
            ("a field", ErrorCode::BadArguments, command(&format!(r#"tab.close","tab":"tab_1","{}":1"#, of("x")))),
            ("a field in a field", ErrorCode::BadArguments, command(&format!(r#"setting.set","setting":{{"name":"dim_panes","value":true,"{}":1}}"#, of("x")))),
            ("an id", ErrorCode::BadArguments, command(&format!(r#"tab.close","tab":"{}""#, of("\\u200b")))),
            ("a word", ErrorCode::BadArguments, command(&format!(r#"setting.set","setting":{{"name":"{}"}}"#, of("\u{7f}")))),
            ("too much", ErrorCode::TooLarge, command(&format!(r#"agent.send","to":"agt_1","text":"{}""#, "\\n".repeat(CLIENT_BYTES_MAX as usize / 2)))),
            ("a list in a command", ErrorCode::BadArguments, command(&format!(r#"tab.close","tab":{}"#, list("0,")))),
        ];
        for (what, code, message) in cases.into_iter().filter(|(what, ..)| all || ["a command", "a field in a field"].contains(what)) {
            let (BadMessage { request, refusal }, most) = refused(&message);
            eprintln!("{what}: {:.2} times", most as f64 / message.len() as f64);
            let named = code != ErrorCode::BadMessage;
            assert_eq!((refusal.code(), request.map(|id| id.to_string())), (code, named.then(|| ID.into())), "{what}");
            assert!(write(&refusal).len() < 32 << 10, "{what}: {} bytes", write(&refusal).len());
            assert!(most <= READ_FACTOR_MAX * message.len(), "{what}: {most} bytes for {}", message.len());
        }
    }
}

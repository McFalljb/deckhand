//! The native code editor, diff, Markdown and image views over core documents
//! (docs/plans/gpui-frontend-rewrite.md, W1-B). [`doc_sync`] has the protocol, [`doc_store`] the
//! window's open documents; the views draw them.

pub mod blame;
pub mod code_editor;
pub mod diff_view;
pub mod doc_store;
pub mod doc_sync;
mod editor_bar;
pub mod find;
pub mod git_marks;
mod image_decode;
pub mod image_view;
pub mod languages;
pub mod local_images;
pub mod markdown_view;
pub mod ops;
pub mod palette;
pub mod settings;

/// What `work` gives, and how long this thread was at it: not what the machine gave to others meanwhile.
#[cfg(test)]
fn timed<R>(work: impl FnOnce() -> R) -> (R, std::time::Duration) {
    let now = || {
        let mut at = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        assert_eq!(unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) }, 0);
        std::time::Duration::new(at.tv_sec as u64, at.tv_nsec as u32)
    };
    let start = now();
    let out = work();
    (out, now() - start)
}

/// The views' keys. Once, after `deckhand_kit::init` (which has the code editor's).
pub fn init(cx: &mut gpui_kit::App) {
    languages::init();
    diff_view::init(cx);
    markdown_view::init(cx);
}
